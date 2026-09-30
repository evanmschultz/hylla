//! Tauri prompt-group commands over the shared `settings.db` repository.
//!
//! Each command is a thin wrapper over a public off-Tauri `*_impl` core.  The
//! cores accept a real [`SettingsDb`] directly so their full operation sequence
//! can be tested without constructing a Tauri application or managed state.

use hylla_settings::{
    Description, GroupCreateError, GroupDeleteError, ProfileName, PromptGroup, PromptGroupError,
    ReferencingTemplate, SettingsDb, SettingsError,
};
use tauri::State;

use crate::hylla::HyllaState;

/// One registered prompt group on the IPC wire.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct PromptGroupWire {
    /// The user-declared, normalized group name.
    pub name: String,
    /// Last-write time as Unix seconds.
    pub updated_at: i64,
}

/// The template-key portion carried by an in-use delete refusal.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ReferencingTemplateWire {
    /// Node-type half of the referencing template key.
    pub node_type: String,
    /// Action half of the referencing template key.
    pub action: String,
}

/// Typed prompt-group failure returned by both the off-Tauri cores and IPC.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum GroupCommandError {
    /// The supplied name could not form a visible prompt-group key.
    InvalidName {
        /// The exact name supplied by the caller.
        name: String,
        /// The parser's diagnostic.
        message: String,
    },
    /// A create carried a description that shows nothing.
    InvalidDescription {
        /// A short plain line saying what is needed.
        message: String,
    },
    /// The requested group does not exist.
    NotFound {
        /// The normalized key that was looked up.
        name: String,
    },
    /// A create used a name that is taken (DL-383 item 2).
    AlreadyExists {
        /// The normalized key the create used.
        name: String,
    },
    /// Templates still reference the group, so deletion was refused.
    InUse {
        /// The normalized key whose deletion was refused.
        name: String,
        /// Every referencing template key, in repository order.
        templates: Vec<ReferencingTemplateWire>,
    },
    /// Saved profiles still name the group, so deletion was refused.
    NamedByProfiles {
        /// The normalized key whose deletion was refused.
        name: String,
        /// Every naming profile, ascending.
        profiles: Vec<String>,
    },
    /// Storage, reconstruction, or contention failed.
    Settings {
        /// The underlying settings diagnostic.
        message: String,
    },
}

fn parse_name(name: &str) -> Result<ProfileName, GroupCommandError> {
    ProfileName::parse(name).map_err(|error| GroupCommandError::InvalidName {
        name: name.to_owned(),
        message: error.to_string(),
    })
}

fn to_wire(group: PromptGroup) -> PromptGroupWire {
    PromptGroupWire {
        name: group.name.as_str().to_owned(),
        updated_at: group.updated_at.unix_timestamp(),
    }
}

fn referencing_template_to_wire(template: ReferencingTemplate) -> ReferencingTemplateWire {
    ReferencingTemplateWire {
        node_type: template.node_type,
        action: template.action,
    }
}

impl From<SettingsError> for GroupCommandError {
    fn from(error: SettingsError) -> Self {
        Self::Settings {
            message: error.to_string(),
        }
    }
}

impl From<PromptGroupError> for GroupCommandError {
    fn from(error: PromptGroupError) -> Self {
        match error {
            PromptGroupError::NotFound { name } => Self::NotFound {
                name: name.as_str().to_owned(),
            },
            PromptGroupError::InUse { name, templates } => Self::InUse {
                name: name.as_str().to_owned(),
                templates: templates
                    .into_iter()
                    .map(referencing_template_to_wire)
                    .collect(),
            },
            PromptGroupError::Settings(error) => error.into(),
        }
    }
}

impl From<GroupCreateError> for GroupCommandError {
    fn from(error: GroupCreateError) -> Self {
        match error {
            GroupCreateError::AlreadyExists { name } => Self::AlreadyExists {
                name: name.as_str().to_owned(),
            },
            GroupCreateError::Settings(error) => error.into(),
        }
    }
}

impl From<GroupDeleteError> for GroupCommandError {
    fn from(error: GroupDeleteError) -> Self {
        match error {
            GroupDeleteError::NamedByProfiles { name, profiles } => Self::NamedByProfiles {
                name: name.as_str().to_owned(),
                profiles: profiles.iter().map(|p| p.as_str().to_owned()).collect(),
            },
            GroupDeleteError::Group(error) => error.into(),
        }
    }
}

/// Creates a described prompt group; a name taken by a row or by a shipped
/// component standing beneath the rows is refused (DL-383 item 2). A component
/// with no description cannot be chosen (DL-378).
pub async fn group_create_impl(
    settings: &SettingsDb,
    name: &str,
    description: &str,
) -> Result<(), GroupCommandError> {
    let name = parse_name(name)?;
    let description =
        Description::parse(description).map_err(|_| GroupCommandError::InvalidDescription {
            message: "Add a description: say what this component is for.".to_owned(),
        })?;
    let shipped =
        hylla_workflow::shipped_prompt_components().map_err(|e| GroupCommandError::Settings {
            message: e.to_string(),
        })?;
    settings
        .group_create_described(shipped, &name, &description)
        .await
        .map_err(Into::into)
}

/// Fetches one prompt group using the settings repository.
pub async fn group_get_impl(
    settings: &SettingsDb,
    name: &str,
) -> Result<PromptGroupWire, GroupCommandError> {
    let name = parse_name(name)?;
    settings
        .group_get(&name)
        .await
        .map(to_wire)
        .map_err(Into::into)
}

/// Lists every prompt group, fully drained and ordered by name.
pub async fn group_list_impl(
    settings: &SettingsDb,
) -> Result<Vec<PromptGroupWire>, GroupCommandError> {
    let listing = settings.group_list(None).await?;
    Ok(listing.items.into_iter().map(to_wire).collect())
}

/// Deletes a prompt group, preserving typed in-use refusals.
pub async fn group_delete_impl(
    settings: &SettingsDb,
    name: &str,
) -> Result<bool, GroupCommandError> {
    let name = parse_name(name)?;
    settings.group_delete(&name).await.map_err(Into::into)
}

/// Creates a user-named, described prompt group.
#[tauri::command]
pub async fn hylla_group_create(
    state: State<'_, HyllaState>,
    name: String,
    description: String,
) -> Result<(), GroupCommandError> {
    group_create_impl(state.settings(), &name, &description).await
}

/// Fetches one prompt group by name.
#[tauri::command]
pub async fn hylla_group_get(
    state: State<'_, HyllaState>,
    name: String,
) -> Result<PromptGroupWire, GroupCommandError> {
    group_get_impl(state.settings(), &name).await
}

/// Lists every prompt group, fully drained and ordered by name.
#[tauri::command]
pub async fn hylla_group_list(
    state: State<'_, HyllaState>,
) -> Result<Vec<PromptGroupWire>, GroupCommandError> {
    group_list_impl(state.settings()).await
}

/// Deletes a prompt group unless persisted templates still reference it.
#[tauri::command]
pub async fn hylla_group_delete(
    state: State<'_, HyllaState>,
    name: String,
) -> Result<bool, GroupCommandError> {
    group_delete_impl(state.settings(), &name).await
}
