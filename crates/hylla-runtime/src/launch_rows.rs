//! The start rows a launch in one folder may pick from: every start profile and every start
//! component the folder's project keeps and the user keeps, each name once, with where it was
//! found.
//!
//! A row of the project's stands in place of the user's row of the same name, as a launch finds
//! it ([`crate::start_scope`]). The project's repository file is not read, as a launch does not
//! read it.

use std::path::Path;

use hylla_settings::{
    ProfileName, RowHome, SettingsDb, StartComponent, StartPart, StartProfile, StartScope,
};

use crate::launch::{LaunchListError, start_scope};
use crate::settings_ready::settings_ready;

/// The start rows a launch in one folder may pick from.
#[derive(Debug, Clone, Default)]
pub struct LaunchRows {
    /// The project the folder is in, by its key ([`crate::start_scope`]): the real path of its
    /// repository's common git folder, else of its root folder; `None` when it is in none, and
    /// the user's rows alone are listed.
    pub project: Option<String>,
    /// Every start profile, by name, each once.
    pub profiles: Vec<RowProfile>,
    /// Every start component, by name, each once.
    pub components: Vec<RowComponent>,
}

impl LaunchRows {
    /// The start profile named `name`, as a launch in the folder finds it.
    #[must_use]
    pub fn profile(&self, name: &str) -> Option<&RowProfile> {
        self.profiles.iter().find(|row| row.name.as_str() == name)
    }

    /// The start component named `name`, as a launch in the folder finds it.
    #[must_use]
    pub fn component(&self, name: &str) -> Option<&RowComponent> {
        self.components.iter().find(|row| row.name.as_str() == name)
    }
}

/// One start profile a launch may pick.
#[derive(Clone, PartialEq, Eq)]
pub struct RowProfile {
    /// The profile's name.
    pub name: ProfileName,
    /// Where it was found: the project's rows or the user's rows.
    pub home: RowHome,
    /// Each `NAME=value` word of its before text, in order.
    pub before: Vec<String>,
    /// The model that fills `{model}` when the launch gives none; empty names none.
    pub model: String,
    /// The component at each place, in launch order. Place one is the first.
    pub places: Vec<ProfileName>,
}

/// Shows the names and the counts, never the before text: it is the person's own shell text
/// and may hold a secret, and a `Debug` form ends up in logs.
impl std::fmt::Debug for RowProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RowProfile")
            .field("name", &self.name)
            .field("home", &self.home)
            .field("before", &self.before.len())
            .field("model", &self.model)
            .field("places", &self.places)
            .finish()
    }
}

/// One start component a launch may put in its line.
#[derive(Clone, PartialEq, Eq)]
pub struct RowComponent {
    /// The component's name.
    pub name: ProfileName,
    /// Where it was found: the project's rows or the user's rows.
    pub home: RowHome,
    /// Each word as a person reads it: its text as stored, each slot as its name in braces.
    pub words: Vec<String>,
}

/// Shows the name and the count of words, never their text, as [`RowProfile`] does.
impl std::fmt::Debug for RowComponent {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RowComponent")
            .field("name", &self.name)
            .field("home", &self.home)
            .field("words", &self.words.len())
            .finish()
    }
}

fn row_profile(row: StartProfile, home: RowHome) -> RowProfile {
    RowProfile {
        name: row.name,
        home,
        before: row
            .before
            .split(' ')
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect(),
        model: row.model,
        places: row
            .components
            .into_iter()
            .map(|entry| entry.component)
            .collect(),
    }
}

fn row_component(row: StartComponent, home: RowHome) -> RowComponent {
    RowComponent {
        name: row.name,
        home,
        words: row
            .words
            .iter()
            .map(|word| {
                word.iter()
                    .map(|part| match part {
                        StartPart::Text(text) => text.clone(),
                        StartPart::Slot(slot) => format!("{{{slot}}}"),
                    })
                    .collect()
            })
            .collect(),
    }
}

/// Every start profile and start component a launch in `start_folder` finds, each name once:
/// the rows of the folder's project first, then each row of the user's whose name the project
/// does not hold, ordered by name. The shipped agent types and start rows are seeded first, as
/// [`settings_ready`] seeds them.
///
/// # Errors
/// [`LaunchListError::NotReady`] when the seed fails; [`LaunchListError::Read`] when the rows
/// cannot be read.
pub async fn launch_rows(
    settings: &SettingsDb,
    start_folder: &Path,
) -> Result<LaunchRows, LaunchListError> {
    settings_ready(settings)
        .await
        .map_err(LaunchListError::NotReady)?;
    let scope = start_folder
        .to_str()
        .map_or_else(StartScope::user, start_scope);
    let project = scope.project_key().map(str::to_owned);
    let (mut profiles, mut components) = (Vec::new(), Vec::new());
    if let Some(key) = &project {
        let own = settings
            .project_start_profile_list(key, None)
            .await
            .map_err(LaunchListError::Read)?
            .items;
        profiles.extend(
            own.into_iter()
                .map(|row| row_profile(row, RowHome::Project)),
        );
        let own = settings
            .project_start_component_list(key, None)
            .await
            .map_err(LaunchListError::Read)?
            .items;
        components.extend(
            own.into_iter()
                .map(|row| row_component(row, RowHome::Project)),
        );
    }
    for row in settings
        .start_profile_list(None)
        .await
        .map_err(LaunchListError::Read)?
        .items
    {
        if !profiles
            .iter()
            .any(|kept: &RowProfile| kept.name == row.name)
        {
            profiles.push(row_profile(row, RowHome::User));
        }
    }
    for row in settings
        .start_component_list(None)
        .await
        .map_err(LaunchListError::Read)?
        .items
    {
        if !components
            .iter()
            .any(|kept: &RowComponent| kept.name == row.name)
        {
            components.push(row_component(row, RowHome::User));
        }
    }
    profiles.sort_by(|a, b| a.name.as_str().cmp(b.name.as_str()));
    components.sort_by(|a, b| a.name.as_str().cmp(b.name.as_str()));
    Ok(LaunchRows {
        project,
        profiles,
        components,
    })
}

#[cfg(test)]
mod tests {
    use hylla_settings::{AgentTypeKey, CallSave, LaunchCall, RowHome, SettingsDb};

    use super::launch_rows;
    use crate::launch::start_scope;

    /// A launch in a project lists the project's rows with the user's: a row the project saved
    /// shows as the project's, a shipped row as the user's, and a component's slot as its name
    /// in braces. A folder in another project does not list them.
    ///
    /// Red: in `launch_rows`, delete the `if let Some(key) = &project { .. }` block, and the
    /// project's rows are not listed.
    #[tokio::test]
    async fn a_folder_lists_its_projects_rows_before_the_users() {
        let temp = tempfile::tempdir().expect("tempdir");
        let root = std::fs::canonicalize(temp.path())
            .expect("the real path")
            .join("project");
        std::fs::create_dir_all(root.join(".git")).expect("the project's .git");
        let other = temp.path().join("other");
        std::fs::create_dir_all(&other).expect("another folder");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        settings
            .seed_default_start_rows()
            .await
            .expect("the shipped start rows");
        settings
            .seed_default_agent_types()
            .await
            .expect("the shipped agent types");
        let call = LaunchCall {
            words: vec!["6.2=default".to_owned()],
            ..LaunchCall::default()
        };
        let save = CallSave {
            profile: Some("mine".to_owned()),
            ..CallSave::default()
        }
        .read()
        .expect("a save");
        let scope = start_scope(root.to_str().expect("utf8"));
        settings
            .agent_type_call_save_in(
                &scope,
                AgentTypeKey::Name("builder"),
                None,
                &call.edits().expect("edits"),
                &save,
            )
            .await
            .expect("the project's save");

        let listed = launch_rows(&settings, &root).await.expect("the rows");
        assert_eq!(listed.project.as_deref(), root.join(".git").to_str());
        let mine = listed.profile("mine").expect("the project's profile");
        assert_eq!(mine.home, RowHome::Project);
        assert_eq!(mine.places.len(), 8, "{mine:?}");
        assert_eq!(mine.places[5].as_str(), "mine-claude-permission-mode");
        let shipped = listed.profile("claude-code").expect("the shipped profile");
        assert_eq!(shipped.home, RowHome::User);
        assert!(
            shipped.before.iter().all(|word| word.contains('=')),
            "{shipped:?}"
        );
        let made = listed
            .component("mine-claude-permission-mode")
            .expect("the project's component");
        assert_eq!(made.home, RowHome::Project);
        assert_eq!(made.words, ["--permission-mode", "default"]);
        let name = listed
            .component("claude-name")
            .expect("a shipped component");
        assert_eq!(name.words, ["--name", "{name}"]);
        let names: Vec<&str> = listed
            .profiles
            .iter()
            .map(|row| row.name.as_str())
            .collect();
        let mut sorted = names.clone();
        sorted.sort_unstable();
        assert_eq!(names, sorted, "ordered by name");

        let elsewhere = launch_rows(&settings, &other).await.expect("the rows");
        assert!(elsewhere.profile("mine").is_none());
        assert!(elsewhere.component("mine-claude-permission-mode").is_none());
        assert!(elsewhere.profile("claude-code").is_some());
    }
}
