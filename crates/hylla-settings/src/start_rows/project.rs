//! Start rows by project: the rows one project keeps in the user's database, and the rows its
//! repository shares in its own file, each read before the user's own rows.
//!
//! A project's start rows are held by its key. A git repository is one project for its main
//! checkout and every linked worktree, keyed by the real path of the repository's common git
//! folder; a folder outside git is keyed by its own real path. The launch works the key out from
//! its start folder.
//!
//! A launch finds each row by its name in three homes, and the first home that holds it wins:
//! the project's rows in the user's database, then the repository file [`REPO_FILE`] below the
//! project's root folder, then the user's own rows. The start profile, the
//! type's default profile and each component are found this way each on its own, so a profile
//! of the repository file may use a component of the user's, and a project may change one
//! component of a profile it does not change.
//!
//! No launch reads a repository file yet: its rows would choose the program and the before text
//! a launch runs from what a cloned repository holds, so the launch's scope holds no repository
//! rows until a trust step for them is ruled.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use time::OffsetDateTime;

use super::{
    COMPONENT_COLUMNS, ComponentDeclaration, PROFILE_COLUMNS, ProfileDeclaration, StartComponent,
    StartEntry, StartProfile, StartRowsError, StartWord, check_component, check_naming_profile_in,
    check_profile_model, component_present, decode_entries, decode_words, entries_json,
    row_to_component, row_to_profile, screen_stored, stored_name, unread, words_json,
};
use crate::db::{Query, Transaction, TransactionBehavior, Value};
use crate::key_shape::key_like;
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::util::{Listing, list_drained, list_drained_params};
use crate::{AgentTypeRow, ProfileName, SealDriverError, SettingsDb, SettingsError};

/// The repository file of a project, below its root folder.
pub const REPO_FILE: &str = ".hylla/hylla.json";

/// The one version of the repository file this build reads.
const REPO_FILE_VERSION: u32 = 1;

/// The largest repository file read, in bytes. A file of start rows is small; a larger one is
/// refused before it is read whole.
const REPO_FILE_LIMIT: u64 = 1024 * 1024;

/// Where a start row was found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowHome {
    /// The project's own rows in the user's database.
    Project,
    /// The repository file of the project, shared through the repository.
    RepoFile,
    /// The user's own rows, for every project.
    User,
}

impl RowHome {
    /// The key a report names this home by: `project`, `repository_file` or `user`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Self::Project => "project",
            Self::RepoFile => "repository_file",
            Self::User => "user",
        }
    }

    /// The words a person reads for this home.
    #[must_use]
    pub fn label(self) -> &'static str {
        match self {
            Self::Project => "this project's rows",
            Self::RepoFile => "the repository file",
            Self::User => "the user's rows",
        }
    }
}

/// One profile of the repository file, checked.
#[derive(Clone)]
struct RepoProfile {
    before: String,
    entries: Vec<StartEntry>,
    model: String,
}

/// The start rows a project's repository file holds, each checked as a stored row is checked.
/// Empty when the project has no such file.
#[derive(Clone, Default)]
pub struct RepoRows {
    /// The file read; `None` when there is none.
    file: Option<PathBuf>,
    components: BTreeMap<ProfileName, Vec<StartWord>>,
    profiles: BTreeMap<ProfileName, RepoProfile>,
    /// Each agent type's start profile in this project, by the type's name.
    type_profiles: BTreeMap<String, ProfileName>,
}

/// Shows the file and how many rows it holds, never a before text: it may hold a secret.
impl std::fmt::Debug for RepoRows {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RepoRows")
            .field("file", &self.file)
            .field("components", &self.components.len())
            .field("profiles", &self.profiles.len())
            .field("type_profiles", &self.type_profiles.len())
            .finish()
    }
}

/// Why a repository file is refused. A launch in its project stops: no row of the file is
/// used in part, and none is skipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RepoFileError {
    /// The file.
    pub file: PathBuf,
    /// The row the refusal is about, when it is about one: its kind and name, or its number
    /// when its name looks like a key value.
    pub row: Option<String>,
    /// Why. It never shows a text of the file.
    pub reason: String,
}

impl std::fmt::Display for RepoFileError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "the repository file {} is refused: ",
            self.file.display()
        )?;
        if let Some(row) = &self.row {
            write!(f, "{row}: ")?;
        }
        f.write_str(&self.reason)
    }
}

impl std::error::Error for RepoFileError {}

/// The shape of the repository file. Each row has the shape of a shipped seed row.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileShape {
    version: u32,
    #[serde(default)]
    start_components: Vec<NamedComponent>,
    #[serde(default)]
    start_profiles: Vec<NamedProfile>,
    #[serde(default)]
    type_profiles: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedComponent {
    name: String,
    declaration: ComponentDeclaration,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NamedProfile {
    name: String,
    declaration: ProfileDeclaration,
}

impl RepoRows {
    /// The rows of the repository file below the project root `root`: none when the file is
    /// not there.
    ///
    /// # Errors
    /// [`RepoFileError`] when the file cannot be read, is larger than 1 MiB, or holds a row
    /// that [`Self::parse`] refuses.
    pub fn read(root: &Path) -> Result<Self, RepoFileError> {
        let file = root.join(REPO_FILE);
        let refused = |reason: String| RepoFileError {
            file: file.clone(),
            row: None,
            reason,
        };
        let size = match std::fs::metadata(&file) {
            Ok(meta) => meta.len(),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Self::default()),
            Err(e) => return Err(refused(format!("it cannot be read: {e}"))),
        };
        if size > REPO_FILE_LIMIT {
            return Err(refused(format!(
                "it holds {size} bytes, more than the {REPO_FILE_LIMIT} a repository file may hold"
            )));
        }
        let text = std::fs::read_to_string(&file)
            .map_err(|e| refused(format!("it cannot be read: {e}")))?;
        Self::parse(&file, &text)
    }

    /// The rows of the repository file `file`, whose text is `text`. Every row meets the
    /// rules a row the store writes meets: a name in the store's form that does not look like a
    /// key value, words that pass the word check, a model that is a model name, and a before
    /// text with no word that looks like a key value, since the file is shared. A profile is
    /// checked whole when a launch reads it, against the components it finds then.
    ///
    /// # Errors
    /// [`RepoFileError`] naming the row: a file that is no such JSON, of another version,
    /// with an unknown key, a name given twice, or a row that breaks a rule.
    pub fn parse(file: &Path, text: &str) -> Result<Self, RepoFileError> {
        let refused = |row: Option<String>, reason: String| RepoFileError {
            file: file.to_path_buf(),
            row,
            reason,
        };
        let shape: FileShape = serde_json::from_str(text)
            .map_err(|e| refused(None, format!("it does not read: {}", unread(&e))))?;
        if shape.version != REPO_FILE_VERSION {
            return Err(refused(
                None,
                format!(
                    "its version is {}, and this build reads version {REPO_FILE_VERSION}",
                    shape.version
                ),
            ));
        }
        let mut rows = Self {
            file: Some(file.to_path_buf()),
            ..Self::default()
        };
        for (at, component) in shape.start_components.into_iter().enumerate() {
            let row = row_label("start component", at, &component.name);
            let name = repo_name(&component.name).map_err(|why| refused(Some(row.clone()), why))?;
            let words = component.declaration.words;
            check_component(&name, &words)
                .map_err(|e| refused(Some(row.clone()), e.to_string()))?;
            if rows.components.insert(name, words).is_some() {
                return Err(refused(Some(row), "the file names it twice".to_owned()));
            }
        }
        for (at, profile) in shape.start_profiles.into_iter().enumerate() {
            let row = row_label("start profile", at, &profile.name);
            let name = repo_name(&profile.name).map_err(|why| refused(Some(row.clone()), why))?;
            let declared = profile.declaration;
            if declared
                .before_text
                .split_whitespace()
                .any(|word| key_like(word).is_some())
            {
                return Err(refused(
                    Some(row),
                    "its before text holds a word that looks like a key value; a shared file \
                     holds no key, so name the variable in the before text of your own rows"
                        .to_owned(),
                ));
            }
            let mut entries = Vec::with_capacity(declared.components.len());
            for place in declared.components {
                let component = repo_name(&place.component).map_err(|why| {
                    refused(Some(row.clone()), format!("a component it names {why}"))
                })?;
                entries.push(StartEntry {
                    component,
                    optional: place.optional,
                });
            }
            check_profile_model(&name, &declared.model)
                .map_err(|e| refused(Some(row.clone()), e.to_string()))?;
            let checked = RepoProfile {
                before: declared.before_text,
                entries,
                model: declared.model,
            };
            if rows.profiles.insert(name, checked).is_some() {
                return Err(refused(Some(row), "the file names it twice".to_owned()));
            }
        }
        for (at, (type_name, profile)) in shape.type_profiles.into_iter().enumerate() {
            let row = row_label("type profile", at, &type_name);
            if key_like(&type_name).is_some() {
                return Err(refused(
                    Some(row),
                    "the agent type's name looks like a key value".to_owned(),
                ));
            }
            let profile = repo_name(&profile)
                .map_err(|why| refused(Some(row.clone()), format!("the profile it names {why}")))?;
            rows.type_profiles.insert(type_name, profile);
        }
        Ok(rows)
    }

    /// The file read; `None` when the project has none.
    #[must_use]
    pub fn file(&self) -> Option<&Path> {
        self.file.as_deref()
    }

    /// Whether the file holds no row.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.components.is_empty() && self.profiles.is_empty() && self.type_profiles.is_empty()
    }
}

/// A row of the repository file as a refusal names it: its kind and name, or its number in
/// its list when the name looks like a key value.
fn row_label(kind: &str, at: usize, raw: &str) -> String {
    if key_like(raw).is_some() {
        format!("{kind} number {}", at + 1)
    } else {
        format!("{kind} {raw:?}")
    }
}

/// A name of the repository file, as the store would write it.
fn repo_name(raw: &str) -> Result<ProfileName, String> {
    if key_like(raw).is_some() {
        return Err("looks like a key value".to_owned());
    }
    stored_name(raw)
        .ok_or_else(|| "is not a start row's name: it is empty or has blank ends".to_owned())
}

/// Where one launch reads its start rows: the project it runs in, by its key, and that
/// project's repository file; or the user's rows alone.
#[derive(Debug, Clone, Default)]
pub struct StartScope {
    project: Option<String>,
    repo: RepoRows,
}

/// The scope of the user's rows alone.
pub(super) static USER_SCOPE: StartScope = StartScope {
    project: None,
    repo: RepoRows {
        file: None,
        components: BTreeMap::new(),
        profiles: BTreeMap::new(),
        type_profiles: BTreeMap::new(),
    },
};

impl StartScope {
    /// The user's rows alone, for a launch in no project.
    #[must_use]
    pub fn user() -> Self {
        Self::default()
    }

    /// The rows of the project whose key is `key`, with the rows of its repository file `repo`,
    /// before the user's own.
    #[must_use]
    pub fn project(key: String, repo: RepoRows) -> Self {
        Self {
            project: Some(key),
            repo,
        }
    }

    /// The project's key: the real path of its repository's common git folder, else of its root
    /// folder.
    #[must_use]
    pub fn project_key(&self) -> Option<&str> {
        self.project.as_deref()
    }

    /// The repository file read; `None` when the project has none.
    #[must_use]
    pub fn repo_file(&self) -> Option<&Path> {
        self.repo.file()
    }
}

/// A component's words as one launch finds them, with where they were found and the stamp
/// a kept call's layout compares.
pub(super) struct FoundWords {
    pub(super) words: Vec<StartWord>,
    pub(super) home: RowHome,
    pub(super) stamp: String,
}

/// The component `name` as `scope` finds it, read in the caller's transaction.
pub(super) fn found_component(
    tx: &Transaction,
    scope: &StartScope,
    name: &ProfileName,
) -> Result<Option<FoundWords>, SettingsError> {
    let text = || Value::Text(name.as_str().to_owned());
    if let Some(project) = &scope.project {
        let mut rows = tx
            .query(
                "SELECT words, updated_at FROM project_start_components
                 WHERE project = ?1 AND name = ?2",
                [Value::Text(project.clone()), text()],
            )
            .seal()?;
        if let Some(row) = rows.next() {
            let raw: String = row.get(0).seal()?;
            let at: String = row.get(1).seal()?;
            return Ok(Some(FoundWords {
                words: decode_words(name.as_str(), &raw)?,
                home: RowHome::Project,
                stamp: format!("project {at}"),
            }));
        }
    }
    if let Some(words) = scope.repo.components.get(name) {
        return Ok(Some(FoundWords {
            words: words.clone(),
            home: RowHome::RepoFile,
            stamp: repo_stamp(words)?,
        }));
    }
    let mut rows = tx
        .query(
            "SELECT words, updated_at FROM start_components WHERE name = ?1",
            [text()],
        )
        .seal()?;
    match rows.next() {
        Some(row) => {
            let raw: String = row.get(0).seal()?;
            let at: String = row.get(1).seal()?;
            Ok(Some(FoundWords {
                words: decode_words(name.as_str(), &raw)?,
                home: RowHome::User,
                stamp: at,
            }))
        }
        None => Ok(None),
    }
}

/// The stamp of a component of the repository file: the FNV-1a hash of its stored words, so a
/// kept call's layout sees a change to them. The file keeps no time of its own.
fn repo_stamp(words: &[StartWord]) -> Result<String, SettingsError> {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in words_json(words)?.bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    Ok(format!("repository file {hash:016x}"))
}

/// The profile `name` as `scope` finds it, read in the caller's transaction, with where it
/// was found.
pub(super) fn found_profile(
    tx: &Transaction,
    scope: &StartScope,
    name: &ProfileName,
) -> Result<Option<(StartProfile, RowHome)>, SettingsError> {
    let text = || Value::Text(name.as_str().to_owned());
    if let Some(project) = &scope.project {
        let mut rows = tx
            .query(
                &format!(
                    "SELECT {PROFILE_COLUMNS} FROM project_start_profiles
                     WHERE project = ?1 AND name = ?2"
                ),
                [Value::Text(project.clone()), text()],
            )
            .seal()?;
        if let Some(row) = rows.next() {
            return Ok(Some((row_to_profile(&row)?, RowHome::Project)));
        }
    }
    if let Some(profile) = scope.repo.profiles.get(name) {
        let read = StartProfile {
            uuid: String::new(),
            name: name.clone(),
            before: profile.before.clone(),
            components: profile.entries.clone(),
            model: profile.model.clone(),
            created_at: OffsetDateTime::UNIX_EPOCH,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        };
        return Ok(Some((read, RowHome::RepoFile)));
    }
    let mut rows = tx
        .query(
            &format!("SELECT {PROFILE_COLUMNS} FROM start_profiles WHERE name = ?1"),
            [text()],
        )
        .seal()?;
    match rows.next() {
        Some(row) => Ok(Some((row_to_profile(&row)?, RowHome::User))),
        None => Ok(None),
    }
}

/// The start profile the agent type `row` starts with in `scope`, and where that was set:
/// the project's own choice, then the repository file's, then the type's. `None` when none
/// names one.
pub(super) fn type_default(
    tx: &Transaction,
    scope: &StartScope,
    row: &AgentTypeRow,
) -> Result<Option<(ProfileName, RowHome)>, SettingsError> {
    let unusable = |table: &str| {
        SettingsError::CorruptRow(format!(
            "{table}.profile is not a start profile name for agent type {:?}",
            row.id
        ))
    };
    if let Some(project) = &scope.project {
        let mut rows = tx
            .query(
                "SELECT profile FROM project_type_profiles WHERE project = ?1 AND agent_type = ?2",
                [Value::Text(project.clone()), Value::Text(row.id.clone())],
            )
            .seal()?;
        if let Some(found) = rows.next() {
            let raw: String = found.get(0).seal()?;
            let name = stored_name(&raw).ok_or_else(|| unusable("project_type_profiles"))?;
            return Ok(Some((name, RowHome::Project)));
        }
    }
    if let Some(name) = scope.repo.type_profiles.get(&row.declaration.name) {
        return Ok(Some((name.clone(), RowHome::RepoFile)));
    }
    let stored = &row.declaration.profile;
    if stored.is_empty() {
        return Ok(None);
    }
    let name = stored_name(stored).ok_or_else(|| unusable("agent_types"))?;
    Ok(Some((name, RowHome::User)))
}

/// Writes the component `name` of the project `project` in the caller's transaction: a new
/// row, or the row's new words, keeping its uuid and `created_at`. The caller has checked it.
pub(super) fn put_project_component(
    tx: &Transaction,
    project: &str,
    name: &ProfileName,
    words: &[StartWord],
    now: String,
) -> Result<(), SettingsError> {
    tx.execute(
        "INSERT INTO project_start_components (project, name, words, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?4)
         ON CONFLICT (project, name)
         DO UPDATE SET words = excluded.words, updated_at = excluded.updated_at",
        [
            Value::Text(project.to_owned()),
            Value::Text(name.as_str().to_owned()),
            Value::Text(words_json(words)?),
            Value::Text(now),
        ],
    )
    .seal()?;
    Ok(())
}

/// Writes the profile `name` of the project `project` in the caller's transaction, as
/// [`put_project_component`] writes a component. The caller has checked it.
pub(super) fn put_project_profile(
    tx: &Transaction,
    project: &str,
    name: &ProfileName,
    before: String,
    components: &[StartEntry],
    model: String,
    now: String,
) -> Result<(), SettingsError> {
    tx.execute(
        "INSERT INTO project_start_profiles
             (project, name, before_text, components, model, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)
         ON CONFLICT (project, name)
         DO UPDATE SET before_text = excluded.before_text, components = excluded.components,
                       model = excluded.model, updated_at = excluded.updated_at",
        [
            Value::Text(project.to_owned()),
            Value::Text(name.as_str().to_owned()),
            Value::Text(before),
            Value::Text(entries_json(components)?),
            Value::Text(model),
            Value::Text(now),
        ],
    )
    .seal()?;
    Ok(())
}

/// Every profile of the project `project` naming `component`, once each, ascending by name,
/// with its before text and places, as the user's own rows are read for a change to one of
/// their components.
pub(super) fn project_profiles_naming(
    tx: &Transaction,
    project: &str,
    component: &ProfileName,
) -> Result<Vec<(ProfileName, String, Vec<StartEntry>)>, StartRowsError> {
    let rows = tx
        .query(
            "SELECT p.name, p.before_text, p.components FROM project_start_profiles p
             WHERE p.project = ?1
               AND EXISTS (SELECT 1 FROM json_each(p.components) c
                           WHERE CASE WHEN c.type = 'object'
                                      THEN json_extract(c.value, '$.component') = ?2
                                      ELSE 1 END)
             ORDER BY p.name",
            [
                Value::Text(project.to_owned()),
                Value::Text(component.as_str().to_owned()),
            ],
        )
        .seal()?;
    let mut out = Vec::new();
    for row in rows {
        let name: String = row.get(0).seal()?;
        let before: String = row.get(1).seal()?;
        let components: String = row.get(2).seal()?;
        let entries = decode_entries(&name, &components)?;
        let name = stored_name(&name).ok_or_else(|| {
            SettingsError::CorruptRow(
                "a project_start_profiles row has an unusable name".to_owned(),
            )
        })?;
        out.push((name, before, entries));
    }
    Ok(out)
}

/// Every profile of the repository file of `scope` naming `component`, by name.
pub(super) fn repo_profiles_naming(
    scope: &StartScope,
    component: &ProfileName,
) -> Vec<ProfileName> {
    scope
        .repo
        .profiles
        .iter()
        .filter(|(_, profile)| profile.entries.iter().any(|e| &e.component == component))
        .map(|(name, _)| name.clone())
        .collect()
}

/// Whether a profile of any project names `component` in a project that holds no component row
/// of that name, so it reads the user's row.
pub(super) fn project_profile_reads_user_component(
    tx: &Transaction,
    component: &ProfileName,
) -> Result<bool, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM project_start_profiles p
             WHERE EXISTS (SELECT 1 FROM json_each(p.components) c
                           WHERE CASE WHEN c.type = 'object'
                                      THEN json_extract(c.value, '$.component') = ?1
                                      ELSE 1 END)
               AND NOT EXISTS (SELECT 1 FROM project_start_components own
                               WHERE own.project = p.project AND own.name = ?1)
             LIMIT 1",
            [Value::Text(component.as_str().to_owned())],
        )
        .seal()?;
    Ok(rows.next().is_some())
}

/// A profile of a project: its project, name, before text and places.
pub(super) type ProjectProfile = (String, ProfileName, String, Vec<StartEntry>);

/// Every profile of any project naming `component` in a project that holds no component row of
/// that name, so it reads the user's row: its project, name, before text and places, ascending
/// by project and name.
pub(super) fn project_profiles_reading_user_component(
    tx: &Transaction,
    component: &ProfileName,
) -> Result<Vec<ProjectProfile>, StartRowsError> {
    let rows = tx
        .query(
            "SELECT p.project, p.name, p.before_text, p.components FROM project_start_profiles p
             WHERE EXISTS (SELECT 1 FROM json_each(p.components) c
                           WHERE CASE WHEN c.type = 'object'
                                      THEN json_extract(c.value, '$.component') = ?1
                                      ELSE 1 END)
               AND NOT EXISTS (SELECT 1 FROM project_start_components own
                               WHERE own.project = p.project AND own.name = ?1)
             ORDER BY p.project, p.name",
            [Value::Text(component.as_str().to_owned())],
        )
        .seal()?;
    let mut out = Vec::new();
    for row in rows {
        let project: String = row.get(0).seal()?;
        let name: String = row.get(1).seal()?;
        let before: String = row.get(2).seal()?;
        let components: String = row.get(3).seal()?;
        let entries = decode_entries(&name, &components)?;
        let name = stored_name(&name).ok_or_else(|| {
            SettingsError::CorruptRow(
                "a project_start_profiles row has an unusable name".to_owned(),
            )
        })?;
        out.push((project, name, before, entries));
    }
    Ok(out)
}

/// The rows one project kept, as [`SettingsDb::project_start_rows_forget`] counts them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ProjectRowsForgotten {
    /// Start components removed.
    pub components: u64,
    /// Start profiles removed.
    pub profiles: u64,
    /// Choices of an agent type's start profile removed.
    pub type_profiles: u64,
}

impl SettingsDb {
    /// Every project that keeps start rows of its own, by its key, ascending. An explicit
    /// `limit` is truncation and is reported.
    ///
    /// # Errors
    /// Contention past the budget or driver failures.
    pub async fn start_row_projects(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<String>, SettingsError> {
        list_drained(
            self.conn(),
            "SELECT project FROM project_start_components
             UNION SELECT project FROM project_start_profiles
             UNION SELECT project FROM project_type_profiles
             ORDER BY project",
            limit,
            |row| row.get::<String>(0).seal(),
        )
        .await
    }

    /// Lists the start components the project `project` keeps, ascending by name. An
    /// explicit `limit` is truncation and is reported.
    ///
    /// # Errors
    /// Contention past the budget, reconstruction, or driver failures.
    pub async fn project_start_component_list(
        &self,
        project: &str,
        limit: Option<usize>,
    ) -> Result<Listing<StartComponent>, SettingsError> {
        list_drained_params(
            self.conn(),
            &format!(
                "SELECT {COMPONENT_COLUMNS} FROM project_start_components
                 WHERE project = ?1 ORDER BY name"
            ),
            vec![Value::Text(project.to_owned())],
            limit,
            row_to_component,
        )
        .await
    }

    /// Lists the start profiles the project `project` keeps, ascending by name. An explicit
    /// `limit` is truncation and is reported.
    ///
    /// # Errors
    /// Contention past the budget, reconstruction, or driver failures.
    pub async fn project_start_profile_list(
        &self,
        project: &str,
        limit: Option<usize>,
    ) -> Result<Listing<StartProfile>, SettingsError> {
        list_drained_params(
            self.conn(),
            &format!(
                "SELECT {PROFILE_COLUMNS} FROM project_start_profiles
                 WHERE project = ?1 ORDER BY name"
            ),
            vec![Value::Text(project.to_owned())],
            limit,
            row_to_profile,
        )
        .await
    }

    /// Deletes the start profile `name` of the project `project`; `Ok(false)` when it keeps
    /// none. The components it named are untouched, and a profile of that name in the user's
    /// rows stands for the project again.
    ///
    /// # Errors
    /// Contention past the budget or driver failures.
    pub async fn project_start_profile_delete(
        &self,
        project: &str,
        name: &ProfileName,
    ) -> Result<bool, SettingsError> {
        let (project, name) = (project.to_owned(), name.clone());
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let removed = tx
                    .execute(
                        "DELETE FROM project_start_profiles WHERE project = ?1 AND name = ?2",
                        [Value::Text(project), Value::Text(name.as_str().to_owned())],
                    )
                    .seal()?;
                commit_with_lock_retry(tx)?;
                Ok(removed > 0)
            })
            .await
    }

    /// Deletes the start component `name` of the project `project`; `Ok(false)` when it keeps
    /// none. The user's component of that name then stands for the project again, so each
    /// profile of the project naming it is checked with that row first.
    ///
    /// # Errors
    /// [`StartRowsError::NamedByProfiles`] naming the project's profiles that name it when the
    /// user's rows hold no component of that name; [`StartRowsError::BreaksProfile`] naming the
    /// first profile the user's row would leave unable to start; or storage failures.
    pub async fn project_start_component_delete(
        &self,
        project: &str,
        name: &ProfileName,
    ) -> Result<bool, StartRowsError> {
        let (project, name) = (project.to_owned(), name.clone());
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let removed = tx
                    .execute(
                        "DELETE FROM project_start_components WHERE project = ?1 AND name = ?2",
                        [
                            Value::Text(project.clone()),
                            Value::Text(name.as_str().to_owned()),
                        ],
                    )
                    .seal()?;
                if removed == 0 {
                    return Ok(false);
                }
                let naming = project_profiles_naming(&tx, &project, &name)?;
                if !naming.is_empty() && !component_present(&tx, &name)? {
                    let shown = std::iter::once(&name).chain(naming.iter().map(|(p, _, _)| p));
                    screen_stored(shown.map(ProfileName::as_str))?;
                    return Err(StartRowsError::NamedByProfiles {
                        component: name,
                        profiles: Vec::new(),
                        project_profiles: naming
                            .into_iter()
                            .map(|(profile, _, _)| (project.clone(), profile))
                            .collect(),
                    });
                }
                let reads = StartScope::project(project.clone(), RepoRows::default());
                for (profile, before, entries) in naming {
                    check_naming_profile_in(&tx, &reads, &name, None, profile, &before, &entries)?;
                }
                commit_with_lock_retry(tx)?;
                Ok(true)
            })
            .await
    }

    /// Deletes every start row the project `project` keeps: its components, its profiles and
    /// its choices of a type's profile, as for a project folder that is gone. The user's rows
    /// stand for it again.
    ///
    /// # Errors
    /// Contention past the budget or driver failures.
    pub async fn project_start_rows_forget(
        &self,
        project: &str,
    ) -> Result<ProjectRowsForgotten, SettingsError> {
        let project = project.to_owned();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let count = |table: &str| -> Result<u64, SettingsError> {
                    let removed = tx
                        .execute(
                            &format!("DELETE FROM {table} WHERE project = ?1"),
                            [Value::Text(project.clone())],
                        )
                        .seal()?;
                    Ok(u64::try_from(removed).unwrap_or(u64::MAX))
                };
                let forgotten = ProjectRowsForgotten {
                    components: count("project_start_components")?,
                    profiles: count("project_start_profiles")?,
                    type_profiles: count("project_type_profiles")?,
                };
                commit_with_lock_retry(tx)?;
                Ok(forgotten)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agent_types::AgentTypeKey;
    use crate::launch_call::{CallSave, LaunchCall, LineEdits};
    use crate::launcher_arguments::Values;
    use crate::{AgentTypeStartLineError, CallSaveError, SettingsDb};

    const BOARD: &str = "/b/board.json";
    const PROJECT: &str = "/work/project";

    fn name(raw: &str) -> ProfileName {
        ProfileName::parse(raw).expect("name")
    }

    fn file() -> PathBuf {
        PathBuf::from(PROJECT).join(REPO_FILE)
    }

    async fn seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_start_rows().await.expect("seed");
        db.seed_default_agent_types().await.expect("seed the types");
        db
    }

    fn values() -> Values<'static> {
        Values {
            name: Some("ana"),
            board_config: Some(BOARD),
            ..Values::default()
        }
    }

    /// A repository file whose `claude-permission-mode` gives `plan`, and whose profile
    /// `shared` is `codex`'s own places with the repository's `shared-model` component.
    const REPO: &str = r#"{
        "version": 1,
        "start_components": [
            {"name": "claude-permission-mode",
             "declaration": {"words": [[{"text": "--permission-mode"}], [{"text": "plan"}]]}},
            {"name": "shared-model",
             "declaration": {"words": [[{"text": "--model"}], [{"text": "gpt-made-up-1"}]]}}
        ],
        "start_profiles": [
            {"name": "shared",
             "declaration": {"before_text": "",
                             "components": [{"component": "codex-program", "optional": false},
                                            {"component": "shared-model", "optional": false},
                                            {"component": "codex-first-prompt", "optional": true}]}}
        ],
        "type_profiles": {"researcher": "shared"}
    }"#;

    fn repo() -> RepoRows {
        RepoRows::parse(&file(), REPO).expect("the file reads")
    }

    fn scope() -> StartScope {
        StartScope::project(PROJECT.to_owned(), repo())
    }

    async fn line(
        db: &SettingsDb,
        scope: &StartScope,
        agent_type: &str,
        profile: Option<&str>,
    ) -> Result<crate::AgentTypeStartLine, AgentTypeStartLineError> {
        let profile = profile.map(name);
        db.agent_type_start_line_in(
            scope,
            AgentTypeKey::Name(agent_type),
            &values(),
            profile.as_ref(),
            &LineEdits::default(),
        )
        .await
    }

    fn texts(line: &crate::AgentTypeStartLine) -> Vec<&str> {
        line.words.iter().map(|word| word.text.as_str()).collect()
    }

    fn home_of(line: &crate::AgentTypeStartLine, component: &str) -> Option<RowHome> {
        line.component_homes
            .iter()
            .find(|(name, _)| name.as_str() == component)
            .map(|(_, home)| *home)
    }

    /// Each row is found in the project's rows, then the repository file, then the user's
    /// rows, each on its own: the repository file's component stands in the user's profile,
    /// a project row stands over the repository file's, and the line says where each came
    /// from. The control is the user's rows alone, which give the shipped words.
    ///
    /// Red: in `found_component`, move the repository file's lookup after the user's rows,
    /// and the line keeps `auto`.
    #[tokio::test]
    async fn a_row_is_found_in_the_project_then_the_repository_file_then_the_users_rows() {
        let db = seeded().await;
        let own = line(&db, &StartScope::user(), "builder", None)
            .await
            .expect("the user's line");
        assert!(texts(&own).contains(&"auto"), "{:?}", texts(&own));
        assert_eq!(own.profile_home, RowHome::User);
        assert_eq!(home_of(&own, "claude-permission-mode"), Some(RowHome::User));
        assert_eq!(own.project, None);

        let shared = line(&db, &scope(), "builder", None)
            .await
            .expect("the project's line");
        assert!(texts(&shared).contains(&"plan"), "{:?}", texts(&shared));
        assert!(!texts(&shared).contains(&"auto"));
        assert_eq!(shared.profile.as_str(), "claude-code");
        assert_eq!(shared.profile_home, RowHome::User);
        assert_eq!(
            home_of(&shared, "claude-permission-mode"),
            Some(RowHome::RepoFile)
        );
        assert_eq!(home_of(&shared, "claude-program"), Some(RowHome::User));
        assert_eq!(shared.project.as_deref(), Some(PROJECT));
        assert_eq!(shared.repo_file.as_deref(), Some(file().as_path()));

        db.conn()
            .execute_batch(
                r#"INSERT INTO project_start_components (project, name, words, created_at,
                       updated_at)
                   VALUES ('/work/project', 'claude-permission-mode',
                       '[[{"text":"--permission-mode"}],[{"text":"default"}]]',
                       '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')"#,
            )
            .await
            .expect("a project row");
        let project = line(&db, &scope(), "builder", None)
            .await
            .expect("the project's line");
        assert!(
            texts(&project).contains(&"default"),
            "{:?}",
            texts(&project)
        );
        assert_eq!(
            home_of(&project, "claude-permission-mode"),
            Some(RowHome::Project)
        );
        let other = StartScope::project("/work/other".to_owned(), RepoRows::default());
        let elsewhere = line(&db, &other, "builder", None).await.expect("a line");
        assert!(
            texts(&elsewhere).contains(&"auto"),
            "another project keeps its own"
        );
    }

    /// The repository file's choice of a type's profile is the type's own in the project, and
    /// a project row's choice stands over it; a profile the launch names stands over both.
    ///
    /// Red: in `type_default`, drop the repository file's lookup, and `researcher` starts
    /// with its own `claude-code`.
    #[tokio::test]
    async fn the_type_starts_with_the_project_profile_its_project_chooses() {
        let db = seeded().await;
        let chosen = line(&db, &scope(), "researcher", None)
            .await
            .expect("the line");
        assert_eq!(chosen.profile.as_str(), "shared");
        assert_eq!(chosen.profile_home, RowHome::RepoFile);
        assert_eq!(
            chosen.type_profile,
            Some((name("shared"), RowHome::RepoFile))
        );
        assert!(
            texts(&chosen).contains(&"gpt-made-up-1"),
            "{:?}",
            texts(&chosen)
        );
        assert_eq!(home_of(&chosen, "codex-program"), Some(RowHome::User));

        let named = line(&db, &scope(), "researcher", Some("claude-code"))
            .await
            .expect("the line");
        assert_eq!(named.profile.as_str(), "claude-code");
        assert_eq!(
            named.type_profile,
            Some((name("shared"), RowHome::RepoFile))
        );

        let id = db
            .agent_type_get_by_name("researcher")
            .await
            .expect("read")
            .expect("the type")
            .id;
        db.conn()
            .execute_batch(&format!(
                "INSERT INTO project_type_profiles (project, agent_type, profile, updated_at)
                 VALUES ('/work/project', '{id}', 'codex', '2026-01-01T00:00:00Z')"
            ))
            .await
            .expect("a project choice");
        let project = line(&db, &scope(), "researcher", None)
            .await
            .expect("the line");
        assert_eq!(project.profile.as_str(), "codex");
        assert_eq!(
            project.type_profile,
            Some((name("codex"), RowHome::Project))
        );
    }

    /// One profile is fetched as the scope finds it, with its home; the user's rows alone do
    /// not hold a profile of the repository file.
    ///
    /// Red: in `start_profile_get_in`, pass `&USER_SCOPE` to `found_profile`.
    #[tokio::test]
    async fn one_profile_is_fetched_as_the_scope_finds_it() {
        let db = seeded().await;
        let (profile, home) = db
            .start_profile_get_in(&scope(), &name("shared"))
            .await
            .expect("the repository file's profile");
        assert_eq!(home, RowHome::RepoFile);
        assert_eq!(profile.components.len(), 3);
        let (_, home) = db
            .start_profile_get_in(&scope(), &name("claude-code"))
            .await
            .expect("the user's profile");
        assert_eq!(home, RowHome::User);
        assert!(matches!(
            db.start_profile_get_in(&StartScope::user(), &name("shared"))
                .await,
            Err(StartRowsError::ProfileNotFound { .. })
        ));
    }

    /// A profile of the repository file that names a component found nowhere is refused
    /// naming the component, not read as a corrupt row.
    #[tokio::test]
    async fn a_repository_profile_naming_a_missing_component_is_refused_naming_it() {
        let db = seeded().await;
        let text = r#"{"version": 1, "start_profiles": [{"name": "loose", "declaration":
            {"before_text": "", "components": [{"component": "nowhere", "optional": false}]}}]}"#;
        let scope = StartScope::project(
            PROJECT.to_owned(),
            RepoRows::parse(&file(), text).expect("reads"),
        );
        let refused = line(&db, &scope, "builder", Some("loose"))
            .await
            .expect_err("a missing component");
        assert!(
            matches!(&refused, AgentTypeStartLineError::Line(inner)
                if matches!(&**inner, StartRowsError::UnknownComponents { missing, .. }
                    if missing.iter().any(|m| m.as_str() == "nowhere"))),
            "{refused:?}"
        );
    }

    /// A repository file is refused whole, naming the file and the row, for an unknown key (in a
    /// component's declaration too), a version this build does not read, a name given twice, a
    /// before text with a key value, a component that breaks the word check, and text that is no
    /// JSON. No refusal shows
    /// the key value.
    ///
    /// Red: in `RepoRows::parse`, drop the before text's key screen.
    #[test]
    fn a_repository_file_that_breaks_a_rule_is_refused_naming_the_row() {
        let key = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGHIJ";
        for (text, want) in [
            (
                r#"{"version": 1, "extra": []}"#.to_owned(),
                "it does not read",
            ),
            (
                r#"{"version": 1, "start_components": [
                    {"name": "a", "declaration": {"words": [[{"text": "x"}]], "extra": []}}]}"#
                    .to_owned(),
                "it does not read",
            ),
            (r#"{"version": 2}"#.to_owned(), "its version is 2"),
            (
                r#"{"version": 1, "start_components": [
                    {"name": "a", "declaration": {"words": [[{"text": "x"}]]}},
                    {"name": "a", "declaration": {"words": [[{"text": "y"}]]}}]}"#
                    .to_owned(),
                "start component \"a\": the file names it twice",
            ),
            (
                format!(
                    r#"{{"version": 1, "start_profiles": [{{"name": "p", "declaration":
                        {{"before_text": "KEY={key}", "components": []}}}}]}}"#
                ),
                "start profile \"p\": its before text holds a word that looks like a key",
            ),
            (
                r#"{"version": 1, "start_components": [
                    {"name": "a", "declaration": {"words": [[{"slot": "nope"}]]}}]}"#
                    .to_owned(),
                "start component \"a\": ",
            ),
            ("not json".to_owned(), "it does not read"),
        ] {
            let refused = RepoRows::parse(&file(), &text).expect_err(want);
            let shown = refused.to_string();
            assert!(
                shown.starts_with(&format!(
                    "the repository file {} is refused: ",
                    file().display()
                )),
                "{shown}"
            );
            assert!(shown.contains(want), "{shown} lacks {want}");
            assert!(!shown.contains(key), "{shown}");
        }
        assert!(
            RepoRows::parse(&file(), r#"{"version": 1}"#)
                .expect("empty")
                .is_empty()
        );
    }

    /// A missing repository file is no rows; a file there is read.
    #[test]
    fn a_missing_repository_file_is_no_rows() {
        let root = tempfile::tempdir().expect("tempdir");
        let none = RepoRows::read(root.path()).expect("no file");
        assert!(none.is_empty() && none.file().is_none());
        std::fs::create_dir(root.path().join(".hylla")).expect("folder");
        std::fs::write(root.path().join(REPO_FILE), REPO).expect("write");
        let read = RepoRows::read(root.path()).expect("the file");
        assert_eq!(read.file(), Some(root.path().join(REPO_FILE).as_path()));
        assert!(!read.is_empty());
    }

    fn plan_call() -> LaunchCall {
        LaunchCall {
            words: vec!["6.2=plan".to_owned()],
            ..LaunchCall::default()
        }
    }

    async fn save_in(
        db: &SettingsDb,
        scope: &StartScope,
        save: CallSave,
    ) -> Result<crate::CallSaved, AgentTypeStartLineError> {
        db.agent_type_call_save_in(
            scope,
            AgentTypeKey::Name("builder"),
            None,
            &plan_call().edits().expect("edits"),
            &save.read().expect("the save reads"),
        )
        .await
    }

    /// A save in a project writes the project's rows: the project reads the saved profile,
    /// and the user's rows and another project do not. With `user`, the save writes the
    /// user's rows, which every project reads.
    ///
    /// Red: in `agent_type_call_save_in`, change `.filter(|_| !save.user)` to
    /// `.filter(|_| false)`.
    #[tokio::test]
    async fn a_save_goes_to_the_project_unless_the_users_rows_are_asked_for() {
        let db = seeded().await;
        let project = StartScope::project(PROJECT.to_owned(), RepoRows::default());
        let saved = save_in(
            &db,
            &project,
            CallSave {
                profile: Some("mine".to_owned()),
                ..CallSave::default()
            },
        )
        .await
        .expect("the save");
        assert_eq!(
            saved.lines(),
            [
                "saved start component \"mine-claude-permission-mode\" for project /work/project",
                "saved start profile \"mine\" for project /work/project",
            ]
        );
        let read = line(&db, &project, "builder", Some("mine"))
            .await
            .expect("the project reads it");
        assert_eq!(read.profile_home, RowHome::Project);
        assert!(texts(&read).contains(&"plan"));
        assert_eq!(
            home_of(&read, "mine-claude-permission-mode"),
            Some(RowHome::Project)
        );
        for elsewhere in [
            StartScope::user(),
            StartScope::project("/work/other".to_owned(), RepoRows::default()),
        ] {
            line(&db, &elsewhere, "builder", Some("mine"))
                .await
                .expect_err("only its project reads it");
        }
        assert!(
            db.start_profile_get(&name("mine")).await.is_err(),
            "the user's rows are unchanged"
        );

        let user = save_in(
            &db,
            &project,
            CallSave {
                profile: Some("everywhere".to_owned()),
                user: true,
                ..CallSave::default()
            },
        )
        .await
        .expect("the save");
        assert_eq!(
            user.lines(),
            [
                "saved start component \"everywhere-claude-permission-mode\" in the user's rows",
                "saved start profile \"everywhere\" in the user's rows",
            ]
        );
        db.start_profile_get(&name("everywhere"))
            .await
            .expect("the user's rows hold it");
    }

    /// A save in a project refuses a name the repository file or the user's rows hold,
    /// naming where; with `replace` its row stands over theirs in this project only, and the
    /// user's row is unchanged.
    ///
    /// Red: in `save_project_rows`, change `found_component(tx, scope, name)?` to
    /// `None::<FoundWords>`.
    #[tokio::test]
    async fn a_project_save_counts_a_name_held_anywhere_as_taken() {
        let db = seeded().await;
        let project = scope();
        let refused = save_in(
            &db,
            &project,
            CallSave {
                components: vec!["6:claude-permission-mode".to_owned()],
                ..CallSave::default()
            },
        )
        .await
        .expect_err("the repository file holds it");
        let shown = refused.to_string();
        assert!(shown.contains("in the repository file"), "{shown}");
        assert!(
            matches!(&refused, AgentTypeStartLineError::Line(inner)
            if matches!(&**inner, StartRowsError::Save(CallSaveError::Taken {
                home: RowHome::RepoFile, ..
            }))),
            "{refused:?}"
        );
        let refused = save_in(
            &db,
            &project,
            CallSave {
                profile: Some("claude-code".to_owned()),
                components: vec!["6:plan-mode".to_owned()],
                ..CallSave::default()
            },
        )
        .await
        .expect_err("the user's rows hold it");
        assert!(refused.to_string().contains("agent types"), "{refused}");

        let before = db
            .start_profile_get(&name("claude-code"))
            .await
            .expect("read");
        let replaced = save_in(
            &db,
            &project,
            CallSave {
                profile: Some("claude-code".to_owned()),
                components: vec!["6:plan-mode".to_owned()],
                replace: true,
                ..CallSave::default()
            },
        )
        .await
        .expect("the replace");
        assert_eq!(
            replaced.lines(),
            [
                "saved start component \"plan-mode\" for project /work/project",
                "replaced start profile \"claude-code\" for project /work/project",
            ]
        );
        let read = line(&db, &project, "builder", None)
            .await
            .expect("the line");
        assert_eq!(read.profile_home, RowHome::Project);
        assert_eq!(home_of(&read, "plan-mode"), Some(RowHome::Project));
        let after = db
            .start_profile_get(&name("claude-code"))
            .await
            .expect("read");
        assert_eq!(after, before, "the user's row is unchanged");
    }

    async fn save_with(
        db: &SettingsDb,
        scope: &StartScope,
        call: &LaunchCall,
        save: CallSave,
    ) -> Result<crate::CallSaved, AgentTypeStartLineError> {
        db.agent_type_call_save_in(
            scope,
            AgentTypeKey::Name("builder"),
            None,
            &call.edits().expect("edits"),
            &save.read().expect("the save reads"),
        )
        .await
    }

    /// Whether `refused` says the change to `component` would break a profile: `profile`, when
    /// it is given.
    fn breaks(refused: &AgentTypeStartLineError, component: &str, profile: Option<&str>) -> bool {
        matches!(refused, AgentTypeStartLineError::Line(inner)
            if matches!(&**inner, StartRowsError::BreaksProfile { component: c, profile: p, .. }
                if c.as_str() == component && profile.is_none_or(|want| p.as_str() == want)))
    }

    /// A project's replace of a component only the user's rows hold puts a new row under every
    /// profile that project reads naming it, the user's too, so each is checked: words that
    /// leave the user's profiles with no program are refused, and nothing is written.
    ///
    /// Red: in `save_project_rows`, change `if held.is_some()` to `if false`.
    #[tokio::test]
    async fn a_project_replace_checks_the_users_profiles_it_stands_under() {
        let db = seeded().await;
        let project = StartScope::project(PROJECT.to_owned(), RepoRows::default());
        let refused = save_with(
            &db,
            &project,
            &LaunchCall::default(),
            CallSave {
                components: vec!["6:claude-program".to_owned()],
                replace: true,
                ..CallSave::default()
            },
        )
        .await
        .expect_err("the user's profile would have no program");
        assert!(breaks(&refused, "claude-program", None), "{refused:?}");
        let read = line(&db, &project, "builder", None)
            .await
            .expect("the line still fills");
        assert_eq!(home_of(&read, "claude-program"), Some(RowHome::User));
    }

    /// A replace in the user's rows checks every project profile that reads the user's
    /// component: words that leave a project's profile with no program are refused.
    ///
    /// Red: in `save_rows`, drop the loop over `project_profiles_reading_user_component`.
    #[tokio::test]
    async fn a_user_replace_checks_the_project_profiles_that_read_it() {
        let db = seeded().await;
        let user = StartScope::user();
        let project = project_reads_the_users_tool(&db).await;
        let read = line(&db, &project, "builder", Some("mine"))
            .await
            .expect("the project reads it");
        assert_eq!(home_of(&read, "tool"), Some(RowHome::User));

        let refused = save_with(
            &db,
            &user,
            &LaunchCall::default(),
            CallSave {
                components: vec!["6:tool".to_owned()],
                replace: true,
                user: true,
                ..CallSave::default()
            },
        )
        .await
        .expect_err("the project's profile would have no program");
        assert!(breaks(&refused, "tool", Some("mine")), "{refused:?}");
        line(&db, &project, "builder", Some("mine"))
            .await
            .expect("the project's line still fills");
    }

    /// A user's tool component and a project profile `mine` that reads it, made by saves.
    async fn project_reads_the_users_tool(db: &SettingsDb) -> StartScope {
        let project = StartScope::project(PROJECT.to_owned(), RepoRows::default());
        save_with(
            db,
            &StartScope::user(),
            &LaunchCall::default(),
            CallSave {
                components: vec!["1:tool".to_owned()],
                user: true,
                ..CallSave::default()
            },
        )
        .await
        .expect("the user's tool");
        let with_tool = LaunchCall {
            uses: vec!["1=tool".to_owned()],
            ..LaunchCall::default()
        };
        save_with(
            db,
            &project,
            &with_tool,
            CallSave {
                profile: Some("mine".to_owned()),
                ..CallSave::default()
            },
        )
        .await
        .expect("the project's profile");
        project
    }

    /// An update of the user's component checks every project profile that reads it: words
    /// that leave a project's profile with no program are refused, and the row is unchanged.
    ///
    /// Red: in `start_component_update`, drop the call to `check_project_profiles_reading`.
    #[tokio::test]
    async fn a_user_update_checks_the_project_profiles_that_read_it() {
        let db = seeded().await;
        let project = project_reads_the_users_tool(&db).await;
        let tool = db.start_component_get(&name("tool")).await.expect("tool");
        let no_program = db
            .start_component_get(&name("claude-permission-mode"))
            .await
            .expect("a component with no program")
            .words;
        let refused = db
            .start_component_update(&name("tool"), &no_program)
            .await
            .expect_err("the project's profile would have no program");
        assert!(
            matches!(&refused, StartRowsError::BreaksProfile { component, profile, .. }
                if component.as_str() == "tool" && profile.as_str() == "mine"),
            "{refused:?}"
        );
        assert_eq!(
            db.start_component_get(&name("tool")).await.expect("kept"),
            tool
        );
        line(&db, &project, "builder", Some("mine"))
            .await
            .expect("the project's line still fills");
    }

    /// A delete of the user's component that a project profile reads is refused naming that
    /// profile and its project; once the project keeps a row of that name, the delete goes.
    ///
    /// Red: in `start_component_delete`, drop `|| !project_profiles.is_empty()`.
    #[tokio::test]
    async fn a_user_delete_is_refused_while_a_project_profile_reads_it() {
        let db = seeded().await;
        let project = project_reads_the_users_tool(&db).await;
        let refused = db
            .start_component_delete(&name("tool"))
            .await
            .expect_err("the project's profile reads it");
        assert!(
            matches!(&refused, StartRowsError::NamedByProfiles { component, profiles, project_profiles }
                if component.as_str() == "tool" && profiles.is_empty()
                    && *project_profiles == [(PROJECT.to_owned(), name("mine"))]),
            "{refused:?}"
        );
        assert_eq!(
            refused.to_string(),
            "start component \"tool\" is named by start profile \"mine\" of project \
             /work/project; take it out of them first"
        );
        line(&db, &project, "builder", Some("mine"))
            .await
            .expect("the project's line still fills");

        let tool = db.start_component_get(&name("tool")).await.expect("tool");
        db.conn()
            .execute(
                "INSERT INTO project_start_components (project, name, words, created_at,
                     updated_at)
                 VALUES (?1, 'tool', ?2, '2026-01-01T00:00:00Z', '2026-01-01T00:00:00Z')",
                [
                    Value::Text(PROJECT.to_owned()),
                    Value::Text(words_json(&tool.words).expect("json")),
                ],
            )
            .await
            .expect("the project's own tool");
        assert!(
            db.start_component_delete(&name("tool"))
                .await
                .expect("gone")
        );
        let read = line(&db, &project, "builder", Some("mine"))
            .await
            .expect("the project reads its own");
        assert_eq!(home_of(&read, "tool"), Some(RowHome::Project));
    }

    /// A project's rows are listed, by project and by row, and each is deleted on its own;
    /// forgetting a project removes the rest and leaves another project's rows.
    ///
    /// Red: in `project_start_rows_forget`, drop the `project_start_profiles` count.
    #[tokio::test]
    async fn a_projects_rows_are_listed_deleted_and_forgotten() {
        let db = seeded().await;
        let project = StartScope::project(PROJECT.to_owned(), RepoRows::default());
        save_in(
            &db,
            &project,
            CallSave {
                profile: Some("mine".to_owned()),
                ..CallSave::default()
            },
        )
        .await
        .expect("the save");
        let other = StartScope::project("/work/other".to_owned(), RepoRows::default());
        save_in(
            &db,
            &other,
            CallSave {
                profile: Some("theirs".to_owned()),
                ..CallSave::default()
            },
        )
        .await
        .expect("the other save");
        assert_eq!(
            db.start_row_projects(None).await.expect("projects").items,
            ["/work/other", "/work/project"]
        );
        let components: Vec<String> = db
            .project_start_component_list(PROJECT, None)
            .await
            .expect("components")
            .items
            .into_iter()
            .map(|c| c.name.as_str().to_owned())
            .collect();
        assert_eq!(components, ["mine-claude-permission-mode"]);
        let profiles: Vec<String> = db
            .project_start_profile_list(PROJECT, None)
            .await
            .expect("profiles")
            .items
            .into_iter()
            .map(|p| p.name.as_str().to_owned())
            .collect();
        assert_eq!(profiles, ["mine"]);

        let refused = db
            .project_start_component_delete(PROJECT, &name("mine-claude-permission-mode"))
            .await
            .expect_err("the project's profile names it and the user keeps none");
        assert!(
            matches!(&refused, StartRowsError::NamedByProfiles { project_profiles, .. }
                if *project_profiles == [(PROJECT.to_owned(), name("mine"))]),
            "{refused:?}"
        );
        assert!(
            db.project_start_profile_delete(PROJECT, &name("mine"))
                .await
                .expect("the profile goes")
        );
        assert!(
            !db.project_start_profile_delete(PROJECT, &name("mine"))
                .await
                .expect("none left")
        );
        assert!(
            db.project_start_component_delete(PROJECT, &name("mine-claude-permission-mode"))
                .await
                .expect("no profile names it now")
        );
        line(&db, &project, "builder", Some("mine"))
            .await
            .expect_err("the project keeps no mine");

        let forgotten = db
            .project_start_rows_forget("/work/other")
            .await
            .expect("forget");
        assert_eq!(
            forgotten,
            ProjectRowsForgotten {
                components: 1,
                profiles: 1,
                type_profiles: 0,
            }
        );
        assert!(
            db.start_row_projects(None)
                .await
                .expect("projects")
                .items
                .is_empty()
        );
    }

    /// A delete of a project's component whose user row stands in its place checks the
    /// project's profiles against the user's row: one that would break is refused.
    ///
    /// Red: in `project_start_component_delete`, drop the loop over `check_naming_profile_in`.
    #[tokio::test]
    async fn a_project_delete_checks_the_profiles_against_the_users_row() {
        let db = seeded().await;
        project_reads_the_users_tool(&db).await;
        let no_program = db
            .start_component_get(&name("claude-permission-mode"))
            .await
            .expect("a component with no program")
            .words;
        let tool = db.start_component_get(&name("tool")).await.expect("tool");
        db.conn()
            .execute_batch(&format!(
                "INSERT INTO project_start_components (project, name, words, created_at,
                     updated_at)
                 VALUES ('{PROJECT}', 'tool', '{}', '2026-01-01T00:00:00Z',
                     '2026-01-01T00:00:00Z');
                 UPDATE start_components SET words = '{}' WHERE name = 'tool';",
                words_json(&tool.words).expect("json"),
                words_json(&no_program).expect("json"),
            ))
            .await
            .expect("the project's own tool over a user row with no program");
        let refused = db
            .project_start_component_delete(PROJECT, &name("tool"))
            .await
            .expect_err("the user's row would leave mine with no program");
        assert!(
            matches!(&refused, StartRowsError::BreaksProfile { profile, .. }
                if profile.as_str() == "mine"),
            "{refused:?}"
        );
        assert_eq!(
            db.project_start_component_list(PROJECT, None)
                .await
                .expect("list")
                .items
                .len(),
            1,
            "nothing was deleted"
        );
    }
}
