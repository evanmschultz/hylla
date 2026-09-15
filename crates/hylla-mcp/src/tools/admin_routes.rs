//! `hylla_admin_routes_{set,list}` — construction-stage orchestrator MCP
//! surface for agent-route declarations.

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Construction-stage failure returned until route persistence is wired.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminRouteToolError {
    /// The operation is routed and advertised, but its ordered storage leaf has
    /// not supplied behavior yet.
    #[error("admin routes operation `{operation}` is not supported until route storage is wired")]
    Unsupported { operation: &'static str },
}

impl From<AdminRouteToolError> for rmcp::ErrorData {
    fn from(err: AdminRouteToolError) -> Self {
        let AdminRouteToolError::Unsupported { operation } = err;
        rmcp::ErrorData::internal_error(
            AdminRouteToolError::Unsupported { operation }.to_string(),
            Some(serde_json::json!({
                "hylla_error": "admin-storage-unsupported",
                "family": "routes",
                "operation": operation,
            })),
        )
    }
}

/// Caller-supplied agent route, locally mirrored for JSON Schema.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentRouteDeclarationWire {
    /// Declaration key resolved at spawn.
    pub agent_type: String,
    /// Open harness-kind label supplied by the caller.
    pub kind: String,
    /// Declared harness profile name.
    pub profile_name: String,
    /// Model id handed to the harness.
    pub model: String,
    /// Reference to the sealed base-policy asset.
    pub base_policy_ref: String,
    /// Upstream executable.
    pub upstream_command: String,
    /// Upstream argv tail, stored exactly as declared.
    #[serde(default)]
    pub upstream_args: Vec<String>,
    /// Environment variable names required upstream, never their values.
    #[serde(default)]
    pub upstream_env_names: Vec<String>,
}

/// Sets one complete agent-route declaration.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminRoutesSetParams {
    /// Complete route declaration supplied by the caller.
    pub route: AgentRouteDeclarationWire,
}

/// Requests a route listing; omission means fully drained.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminRoutesListParams {
    /// Explicit truncation limit; omitted means every route.
    pub limit: Option<u32>,
}

/// Construction-stage object output; handlers cannot produce it until storage lands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminRoutesOutput {}

fn unsupported(operation: &'static str) -> rmcp::ErrorData {
    AdminRouteToolError::Unsupported { operation }.into()
}

#[tool_router(router = admin_routes_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Advertises route set; persistence lands in HG-RS2.
    #[tool(
        name = "hylla_admin_routes_set",
        description = "Orch-only: validates and sets one caller-supplied agent route."
    )]
    async fn hylla_admin_routes_set_tool(
        &self,
        Parameters(_params): Parameters<AdminRoutesSetParams>,
    ) -> Result<Json<AdminRoutesOutput>, rmcp::ErrorData> {
        Err(unsupported("set"))
    }

    /// Advertises route listing; persistence lands in HG-RS2.
    #[tool(
        name = "hylla_admin_routes_list",
        description = "Orch-only: lists agent routes with explicit truncation only."
    )]
    async fn hylla_admin_routes_list_tool(
        &self,
        Parameters(_params): Parameters<AdminRoutesListParams>,
    ) -> Result<Json<AdminRoutesOutput>, rmcp::ErrorData> {
        Err(unsupported("list"))
    }
}
