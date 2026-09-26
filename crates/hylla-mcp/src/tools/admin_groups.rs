//! `hylla_admin_group_{create,get,list,delete}` — orchestrator MCP surface for
//! prompt-group administration over the `settings.db` group registry.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//!
//! A read miss is a typed refusal rather than an empty success: an editing
//! surface must tell an UNKNOWN group from a KNOWN EMPTY one before it offers to
//! write a body, and a blank success collapses the two.

use hylla_settings::{
    Description, GroupDeleteError, ProfileName, PromptGroupError, ReferencingTemplate,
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
            .group_create_described(&name, &description)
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
    /// Registers a described group, replacing the description when it exists.
    #[tool(
        name = "hylla_admin_group_create",
        description = "Orch-only: creates one prompt component with a required description, or replaces an existing one's description."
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
