//! `hylla_admin_group_{create,update,get,list,delete}` — orchestrator MCP surface for
//! prompt-group administration over the `settings.db` group registry.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//!
//! A read miss is a typed refusal rather than an empty success: an editing
//! surface must tell an UNKNOWN group from a KNOWN EMPTY one before it offers to
//! write a body, and a blank success collapses the two.

use hylla_settings::{
    Description, GroupCreateError, GroupDeleteError, ProfileName, PromptGroupError,
    ReferencingTemplate,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Why an admin group call failed, as the caller must branch on it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminGroupToolError {
    /// No group of this name is registered.
    #[error("no prompt group registered under {name:?}")]
    NotFound {
        /// The group the lookup used.
        name: String,
    },
    /// A delete targeted a group templates still key on. The referencing keys
    /// travel with the refusal because the caller's next move is to retire or
    /// re-file exactly those rows.
    #[error("prompt group {name:?} is still keyed on by {} template(s)", templates.len())]
    InUse {
        /// The group the delete targeted.
        name: String,
        /// Every referencing template's key halves, ascending.
        templates: Vec<ReferencingTemplate>,
    },
    /// A create used a name that is taken (DL-383 item 2).
    #[error(
        "a prompt component named {name:?} already exists; pick another name, or change its \
         description with hylla_admin_group_update"
    )]
    AlreadyExists {
        /// The name the create used.
        name: String,
    },
    /// A delete targeted a group saved profiles still name.
    #[error("prompt group {name:?} is still named by profiles {profiles:?}")]
    NamedByProfiles {
        /// The group the delete targeted.
        name: String,
        /// Every naming profile, ascending.
        profiles: Vec<String>,
    },
    /// The caller's group name is not a usable [`ProfileName`].
    #[error(transparent)]
    InvalidName(#[from] hylla_settings::ProfileNameError),
    /// A create carried a description that shows nothing.
    #[error("add a description: say what this component is for")]
    InvalidDescription(#[from] hylla_settings::DescriptionError),
    /// No `settings.db` is wired, or it refused the operation.
    #[error(transparent)]
    Settings(#[from] crate::tools::settings::SettingsModelToolError),
    /// The shipped prompt definitions a create is judged against did not
    /// parse: a build defect, never the caller's.
    #[error(transparent)]
    Shipped(#[from] hylla_prompt::ProfileResolveError),
}

impl From<hylla_settings::SettingsError> for AdminGroupToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        Self::Settings(err.into())
    }
}

/// Lowers the repo's own error, keeping NotFound and InUse distinguishable from
/// a store failure so a surface never reads a refusal as an outage.
impl From<PromptGroupError> for AdminGroupToolError {
    fn from(err: PromptGroupError) -> Self {
        match err {
            PromptGroupError::NotFound { name } => Self::NotFound {
                name: name.as_str().to_string(),
            },
            PromptGroupError::InUse { name, templates } => Self::InUse {
                name: name.as_str().to_string(),
                templates,
            },
            PromptGroupError::Settings(inner) => inner.into(),
        }
    }
}

impl From<GroupCreateError> for AdminGroupToolError {
    fn from(err: GroupCreateError) -> Self {
        match err {
            GroupCreateError::AlreadyExists { name } => Self::AlreadyExists {
                name: name.as_str().to_string(),
            },
            GroupCreateError::Settings(inner) => inner.into(),
        }
    }
}

impl From<GroupDeleteError> for AdminGroupToolError {
    fn from(err: GroupDeleteError) -> Self {
        match err {
            GroupDeleteError::NamedByProfiles { name, profiles } => Self::NamedByProfiles {
                name: name.as_str().to_string(),
                profiles: profiles.iter().map(|p| p.as_str().to_string()).collect(),
            },
            GroupDeleteError::Group(inner) => inner.into(),
        }
    }
}

impl From<AdminGroupToolError> for rmcp::ErrorData {
    fn from(err: AdminGroupToolError) -> Self {
        let message = err.to_string();
        match err {
            AdminGroupToolError::NotFound { name } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "group-not-found",
                    "name": name,
                })),
            ),
            AdminGroupToolError::InUse { name, templates } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "group-in-use",
                    "name": name,
                    "templates": templates
                        .iter()
                        .map(|t| serde_json::json!({
                            "node_type": t.node_type,
                            "action": t.action,
                        }))
                        .collect::<Vec<_>>(),
                })),
            ),
            AdminGroupToolError::AlreadyExists { name } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "group-already-exists",
                    "name": name,
                })),
            ),
            AdminGroupToolError::NamedByProfiles { name, profiles } => {
                rmcp::ErrorData::invalid_params(
                    message,
                    Some(serde_json::json!({
                        "hylla_error": "group-named-by-profiles",
                        "name": name,
                        "profiles": profiles,
                    })),
                )
            }
            AdminGroupToolError::InvalidName(_) => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({ "hylla_error": "invalid-prompt-group" })),
            ),
            AdminGroupToolError::InvalidDescription(_) => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({ "hylla_error": "invalid-description" })),
            ),
            AdminGroupToolError::Settings(inner) => inner.into(),
            AdminGroupToolError::Shipped(_) => rmcp::ErrorData::internal_error(message, None),
        }
    }
}

/// Selects one caller-declared prompt group.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminGroupNameParams {
    /// Group name supplied by the caller.
    pub name: String,
}

/// Creates one prompt group (component). The description is REQUIRED: a
/// component nobody can tell apart from another cannot be chosen (DL-378).
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminGroupCreateParams {
    /// Group name supplied by the caller.
    pub name: String,
    /// What the component is for, in one short plain line.
    pub description: String,
}

/// Requests a prompt-group listing; omission means fully drained.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminGroupListParams {
    /// Explicit truncation limit; omitted means every group.
    pub limit: Option<u32>,
}

/// The exact key a write landed on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminGroupNameOutput {
    /// Group the write resolved to, as [`ProfileName`] normalized it.
    pub name: String,
}

/// Outcome of a delete, distinguishing a removed row from an absent one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminGroupDeleteOutput {
    /// Group the delete resolved to.
    pub name: String,
    /// Whether a row was actually removed.
    pub deleted: bool,
}

/// The registered groups, with truncation REPORTED rather than silent.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminGroupListOutput {
    /// Registered group names, ascending.
    pub groups: Vec<String>,
    /// Whether an explicit `limit` cut the listing short.
    pub truncated: bool,
}

impl HyllaServer {
    async fn run_admin_group_create(
        &self,
        params: AdminGroupCreateParams,
    ) -> Result<AdminGroupNameOutput, AdminGroupToolError> {
        let name = ProfileName::parse(&params.name)?;
        let description = Description::parse(&params.description)?;
        self.settings_db()?
            .group_create_described(hylla_prompt::shipped_components()?, &name, &description)
            .await?;
        Ok(AdminGroupNameOutput {
            name: name.as_str().to_string(),
        })
    }

    /// Changes an existing component's description; an absent one is refused,
    /// never created.
    async fn run_admin_group_update(
        &self,
        params: AdminGroupCreateParams,
    ) -> Result<AdminGroupNameOutput, AdminGroupToolError> {
        let name = ProfileName::parse(&params.name)?;
        let description = Description::parse(&params.description)?;
        self.settings_db()?
            .group_set_description(&name, &description)
            .await?;
        Ok(AdminGroupNameOutput {
            name: name.as_str().to_string(),
        })
    }

    /// A miss is the typed refusal, never a blank group a caller would write to.
    async fn run_admin_group_get(
        &self,
        params: AdminGroupNameParams,
    ) -> Result<AdminGroupNameOutput, AdminGroupToolError> {
        let name = ProfileName::parse(&params.name)?;
        let row = self.settings_db()?.group_get(&name).await?;
        Ok(AdminGroupNameOutput {
            name: row.name.as_str().to_string(),
        })
    }

    async fn run_admin_group_list(
        &self,
        params: AdminGroupListParams,
    ) -> Result<AdminGroupListOutput, AdminGroupToolError> {
        let limit = params.limit.map(|n| n as usize);
        let listing = self.settings_db()?.group_list(limit).await?;
        Ok(AdminGroupListOutput {
            groups: listing
                .items
                .into_iter()
                .map(|g| g.name.as_str().to_string())
                .collect(),
            truncated: listing.truncated,
        })
    }

    async fn run_admin_group_delete(
        &self,
        params: AdminGroupNameParams,
    ) -> Result<AdminGroupDeleteOutput, AdminGroupToolError> {
        let name = ProfileName::parse(&params.name)?;
        let deleted = self.settings_db()?.group_delete(&name).await?;
        Ok(AdminGroupDeleteOutput {
            name: name.as_str().to_string(),
            deleted,
        })
    }
}

#[tool_router(router = admin_groups_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Registers a described group; a taken name is refused.
    #[tool(
        name = "hylla_admin_group_create",
        description = "Orch-only: creates one prompt component with a required description. A name that already exists is refused."
    )]
    async fn hylla_admin_group_create_tool(
        &self,
        Parameters(params): Parameters<AdminGroupCreateParams>,
    ) -> Result<Json<AdminGroupNameOutput>, rmcp::ErrorData> {
        self.run_admin_group_create(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Replaces an existing group's description.
    #[tool(
        name = "hylla_admin_group_update",
        description = "Orch-only: changes the description of one existing prompt component."
    )]
    async fn hylla_admin_group_update_tool(
        &self,
        Parameters(params): Parameters<AdminGroupCreateParams>,
    ) -> Result<Json<AdminGroupNameOutput>, rmcp::ErrorData> {
        self.run_admin_group_update(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Returns one registered group; an unregistered name is a typed refusal.
    #[tool(
        name = "hylla_admin_group_get",
        description = "Orch-only: fetches one declared prompt group."
    )]
    async fn hylla_admin_group_get_tool(
        &self,
        Parameters(params): Parameters<AdminGroupNameParams>,
    ) -> Result<Json<AdminGroupNameOutput>, rmcp::ErrorData> {
        self.run_admin_group_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists registered groups, reporting any truncation an explicit limit made.
    #[tool(
        name = "hylla_admin_group_list",
        description = "Orch-only: lists declared prompt groups with explicit truncation only."
    )]
    async fn hylla_admin_group_list_tool(
        &self,
        Parameters(params): Parameters<AdminGroupListParams>,
    ) -> Result<Json<AdminGroupListOutput>, rmcp::ErrorData> {
        self.run_admin_group_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Retires a group, refusing while templates still key on it.
    #[tool(
        name = "hylla_admin_group_delete",
        description = "Orch-only: deletes one prompt group when no template or saved profile still references it."
    )]
    async fn hylla_admin_group_delete_tool(
        &self,
        Parameters(params): Parameters<AdminGroupNameParams>,
    ) -> Result<Json<AdminGroupDeleteOutput>, rmcp::ErrorData> {
        self.run_admin_group_delete(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_settings::SettingsDb;
    use hylla_storage_sqlite::SqliteStorage;

    use super::*;
    use crate::ScopeBinding;

    /// A create reusing the name of a shipped component is refused over MCP
    /// even while that component has no row, since a body write and ingest
    /// both find it existing. Nothing here seeds, so only the shipped layer
    /// the tool passes can refuse it; the control is a fresh name.
    #[tokio::test]
    async fn a_create_reusing_a_shipped_component_name_is_refused() {
        let db = SettingsDb::open_in_memory()
            .await
            .expect("in-memory settings.db");
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_settings(db.clone());
        let shipped = hylla_prompt::shipped_components()
            .expect("shipped")
            .first()
            .expect("the shipped set holds a component")
            .name
            .as_str()
            .to_owned();
        let create = |name: &str| AdminGroupCreateParams {
            name: name.to_owned(),
            description: "my prompts".to_owned(),
        };

        let wire: rmcp::ErrorData = server
            .run_admin_group_create(create(&shipped))
            .await
            .expect_err("a shipped component's name is taken")
            .into();
        assert_eq!(
            wire.data,
            Some(serde_json::json!({"hylla_error": "group-already-exists", "name": shipped})),
            "{wire:?}"
        );
        assert!(
            db.group_list(None).await.expect("list").items.is_empty(),
            "a refused create wrote a row"
        );

        server
            .run_admin_group_create(create("mine"))
            .await
            .expect("a fresh name is free");
    }
}
