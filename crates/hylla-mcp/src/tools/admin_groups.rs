//! `hylla_admin_group_{create,get,list,delete}` — construction-stage
//! orchestrator MCP surface for prompt-group administration.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Construction-stage failure returned until prompt-group persistence is wired.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminGroupToolError {
    /// The operation is routed and advertised, but its ordered storage leaf has
    /// not supplied behavior yet.
    #[error("admin group operation `{operation}` is not supported until group storage is wired")]
    Unsupported { operation: &'static str },
}

impl From<AdminGroupToolError> for rmcp::ErrorData {
    fn from(err: AdminGroupToolError) -> Self {
        let AdminGroupToolError::Unsupported { operation } = err;
        rmcp::ErrorData::internal_error(
            AdminGroupToolError::Unsupported { operation }.to_string(),
            Some(serde_json::json!({
                "hylla_error": "admin-storage-unsupported",
                "family": "group",
                "operation": operation,
            })),
        )
    }
}

/// Selects one caller-declared prompt group.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminGroupNameParams {
    /// Group name supplied by the caller.
    pub name: String,
}

/// Requests a prompt-group listing; omission means fully drained.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminGroupListParams {
    /// Explicit truncation limit; omitted means every group.
    pub limit: Option<u32>,
}

/// Construction-stage object output; handlers cannot produce it until storage lands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminGroupOutput {}

fn unsupported(operation: &'static str) -> rmcp::ErrorData {
    AdminGroupToolError::Unsupported { operation }.into()
}

#[tool_router(router = admin_groups_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Advertises group creation; persistence lands in HG-GS2.
    #[tool(
        name = "hylla_admin_group_create",
        description = "Orch-only: creates or refreshes one declared prompt group."
    )]
    async fn hylla_admin_group_create_tool(
        &self,
        Parameters(_params): Parameters<AdminGroupNameParams>,
    ) -> Result<Json<AdminGroupOutput>, rmcp::ErrorData> {
        Err(unsupported("create"))
    }

    /// Advertises group lookup; persistence lands in HG-GS2.
    #[tool(
        name = "hylla_admin_group_get",
        description = "Orch-only: fetches one declared prompt group."
    )]
    async fn hylla_admin_group_get_tool(
        &self,
        Parameters(_params): Parameters<AdminGroupNameParams>,
    ) -> Result<Json<AdminGroupOutput>, rmcp::ErrorData> {
        Err(unsupported("get"))
    }

    /// Advertises group listing; persistence lands in HG-GS2.
    #[tool(
        name = "hylla_admin_group_list",
        description = "Orch-only: lists declared prompt groups with explicit truncation only."
    )]
    async fn hylla_admin_group_list_tool(
        &self,
        Parameters(_params): Parameters<AdminGroupListParams>,
    ) -> Result<Json<AdminGroupOutput>, rmcp::ErrorData> {
        Err(unsupported("list"))
    }

    /// Advertises group deletion; persistence lands in HG-GS2.
    #[tool(
        name = "hylla_admin_group_delete",
        description = "Orch-only: deletes one prompt group when no template still references it."
    )]
    async fn hylla_admin_group_delete_tool(
        &self,
        Parameters(_params): Parameters<AdminGroupNameParams>,
    ) -> Result<Json<AdminGroupOutput>, rmcp::ErrorData> {
        Err(unsupported("delete"))
    }
}
