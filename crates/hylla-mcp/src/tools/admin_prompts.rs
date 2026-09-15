//! `hylla_admin_prompt_{upsert,get,list,delete}` — construction-stage
//! orchestrator MCP surface for prompt-template administration.
//!
//! Storage behavior lands in the ordered prompt storage leaf. Until then these
//! handlers advertise their final wire schemas and fail loudly with a typed,
//! local unsupported error. Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Construction-stage failure returned until prompt persistence is wired.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminPromptToolError {
    /// The operation is routed and advertised, but its ordered storage leaf has
    /// not supplied behavior yet.
    #[error("admin prompt operation `{operation}` is not supported until prompt storage is wired")]
    Unsupported { operation: &'static str },
}

impl From<AdminPromptToolError> for rmcp::ErrorData {
    fn from(err: AdminPromptToolError) -> Self {
        let AdminPromptToolError::Unsupported { operation } = err;
        rmcp::ErrorData::internal_error(
            AdminPromptToolError::Unsupported { operation }.to_string(),
            Some(serde_json::json!({
                "hylla_error": "admin-storage-unsupported",
                "family": "prompt",
                "operation": operation,
            })),
        )
    }
}

/// Declares one prompt template for an explicit key.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminPromptUpsertParams {
    /// User-declared prompt group; omitted selects the reserved default group.
    pub prompt_group: Option<String>,
    /// User-declared node type.
    pub node_type: String,
    /// User-declared action.
    pub action: String,
    /// Template body supplied by the caller.
    pub template: String,
}

/// Selects one prompt template by its complete key.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminPromptKeyParams {
    /// User-declared prompt group; omitted selects the reserved default group.
    pub prompt_group: Option<String>,
    /// User-declared node type.
    pub node_type: String,
    /// User-declared action.
    pub action: String,
}

/// Selects either one prompt group or the fully drained prompt registry.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminPromptListParams {
    /// Group to list; omitted spans every declared prompt group.
    pub prompt_group: Option<String>,
}

/// Construction-stage object output; handlers cannot produce it until storage lands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminPromptOutput {}

fn unsupported(operation: &'static str) -> rmcp::ErrorData {
    AdminPromptToolError::Unsupported { operation }.into()
}

#[tool_router(router = admin_prompts_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Advertises the prompt upsert contract; persistence lands in HG-PS2.
    #[tool(
        name = "hylla_admin_prompt_upsert",
        description = "Orch-only: declares or replaces one keyed prompt template."
    )]
    async fn hylla_admin_prompt_upsert_tool(
        &self,
        Parameters(_params): Parameters<AdminPromptUpsertParams>,
    ) -> Result<Json<AdminPromptOutput>, rmcp::ErrorData> {
        Err(unsupported("upsert"))
    }

    /// Advertises the exact-key prompt read contract; storage lands in HG-PS2.
    #[tool(
        name = "hylla_admin_prompt_get",
        description = "Orch-only: fetches one prompt template by group, node type, and action."
    )]
    async fn hylla_admin_prompt_get_tool(
        &self,
        Parameters(_params): Parameters<AdminPromptKeyParams>,
    ) -> Result<Json<AdminPromptOutput>, rmcp::ErrorData> {
        Err(unsupported("get"))
    }

    /// Advertises the prompt listing contract; storage lands in HG-PS2.
    #[tool(
        name = "hylla_admin_prompt_list",
        description = "Orch-only: lists prompt templates, optionally within one declared group."
    )]
    async fn hylla_admin_prompt_list_tool(
        &self,
        Parameters(_params): Parameters<AdminPromptListParams>,
    ) -> Result<Json<AdminPromptOutput>, rmcp::ErrorData> {
        Err(unsupported("list"))
    }

    /// Advertises the exact-key prompt delete contract; storage lands in HG-PS2.
    #[tool(
        name = "hylla_admin_prompt_delete",
        description = "Orch-only: deletes one prompt template by group, node type, and action."
    )]
    async fn hylla_admin_prompt_delete_tool(
        &self,
        Parameters(_params): Parameters<AdminPromptKeyParams>,
    ) -> Result<Json<AdminPromptOutput>, rmcp::ErrorData> {
        Err(unsupported("delete"))
    }
}
