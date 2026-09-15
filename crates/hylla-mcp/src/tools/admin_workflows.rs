//! `hylla_admin_workflow_{upsert,get,list}` — construction-stage orchestrator
//! MCP surface for workflow declarations.

use std::collections::BTreeMap;

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::HyllaServer;

/// Construction-stage failure returned until workflow persistence is wired.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminWorkflowToolError {
    /// The operation is routed and advertised, but its ordered storage leaf has
    /// not supplied behavior yet.
    #[error(
        "admin workflow operation `{operation}` is not supported until workflow storage is wired"
    )]
    Unsupported { operation: &'static str },
}

impl From<AdminWorkflowToolError> for rmcp::ErrorData {
    fn from(err: AdminWorkflowToolError) -> Self {
        let AdminWorkflowToolError::Unsupported { operation } = err;
        rmcp::ErrorData::internal_error(
            AdminWorkflowToolError::Unsupported { operation }.to_string(),
            Some(serde_json::json!({
                "hylla_error": "admin-storage-unsupported",
                "family": "workflow",
                "operation": operation,
            })),
        )
    }
}

/// Carries a workflow declaration without importing runtime execution types.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminWorkflowUpsertParams {
    /// Complete workflow declaration supplied by the caller.
    pub definition: BTreeMap<String, Value>,
}

/// Selects one workflow declaration.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminWorkflowGetParams {
    /// Stable workflow id.
    pub id: String,
}

/// Requests a workflow listing; omission means fully drained.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminWorkflowListParams {
    /// Explicit truncation limit; omitted means every definition.
    pub limit: Option<u32>,
}

/// Construction-stage object output; handlers cannot produce it until storage lands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminWorkflowOutput {}

fn unsupported(operation: &'static str) -> rmcp::ErrorData {
    AdminWorkflowToolError::Unsupported { operation }.into()
}

#[tool_router(router = admin_workflows_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Advertises workflow upsert; persistence lands in HG-WS2.
    #[tool(
        name = "hylla_admin_workflow_upsert",
        description = "Orch-only: validates and upserts a caller-supplied workflow declaration."
    )]
    async fn hylla_admin_workflow_upsert_tool(
        &self,
        Parameters(_params): Parameters<AdminWorkflowUpsertParams>,
    ) -> Result<Json<AdminWorkflowOutput>, rmcp::ErrorData> {
        Err(unsupported("upsert"))
    }

    /// Advertises workflow lookup; persistence lands in HG-WS2.
    #[tool(
        name = "hylla_admin_workflow_get",
        description = "Orch-only: fetches one validated workflow declaration by id."
    )]
    async fn hylla_admin_workflow_get_tool(
        &self,
        Parameters(_params): Parameters<AdminWorkflowGetParams>,
    ) -> Result<Json<AdminWorkflowOutput>, rmcp::ErrorData> {
        Err(unsupported("get"))
    }

    /// Advertises workflow listing; persistence lands in HG-WS2.
    #[tool(
        name = "hylla_admin_workflow_list",
        description = "Orch-only: lists declared workflows with explicit truncation only."
    )]
    async fn hylla_admin_workflow_list_tool(
        &self,
        Parameters(_params): Parameters<AdminWorkflowListParams>,
    ) -> Result<Json<AdminWorkflowOutput>, rmcp::ErrorData> {
        Err(unsupported("list"))
    }
}
