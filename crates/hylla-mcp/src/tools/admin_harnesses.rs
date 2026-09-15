//! `hylla_admin_harness_{upsert,list,delete}` — construction-stage orchestrator
//! MCP surface for harness declarations.

use std::collections::BTreeMap;

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::HyllaServer;

/// Construction-stage failure returned until harness persistence is wired.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminHarnessToolError {
    /// The operation is routed and advertised, but its ordered storage leaf has
    /// not supplied behavior yet.
    #[error(
        "admin harness operation `{operation}` is not supported until harness storage is wired"
    )]
    Unsupported { operation: &'static str },
}

impl From<AdminHarnessToolError> for rmcp::ErrorData {
    fn from(err: AdminHarnessToolError) -> Self {
        let AdminHarnessToolError::Unsupported { operation } = err;
        rmcp::ErrorData::internal_error(
            AdminHarnessToolError::Unsupported { operation }.to_string(),
            Some(serde_json::json!({
                "hylla_error": "admin-storage-unsupported",
                "family": "harness",
                "operation": operation,
            })),
        )
    }
}

/// Caller-supplied harness declaration, locally mirrored for JSON Schema.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct HarnessDeclarationWire {
    /// Primary-key profile name.
    pub name: String,
    /// Full argv as declared; elements are never joined or shell-split.
    #[serde(default)]
    pub argv: Vec<String>,
    /// Environment overrides. The storage leaf owns the existing refusal of
    /// persistable secret values.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Working directory; omitted means per-run isolation.
    pub cwd: Option<String>,
    /// Config directory seeded for the harness.
    pub config_dir: String,
    /// Optional caller-supplied MCP seed declaration.
    pub mcp_seed: Option<Value>,
    /// Declared stdout parse-mode token.
    pub output_mode: String,
    /// Per-run timeout in milliseconds.
    pub timeout_ms: u64,
    /// Declared authentication-mode token.
    pub api_auth_mode: String,
    /// Environment variable name holding an API key, never the value.
    pub api_key_env_var: Option<String>,
    /// Optional API base URL override.
    pub api_base_url: Option<String>,
}

/// Upserts one complete harness declaration.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminHarnessUpsertParams {
    /// Complete declaration supplied by the caller.
    pub profile: HarnessDeclarationWire,
}

/// Requests a harness listing; omission means fully drained.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminHarnessListParams {
    /// Explicit truncation limit; omitted means every profile.
    pub limit: Option<u32>,
}

/// Selects one harness profile for deletion.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminHarnessDeleteParams {
    /// Profile name to delete.
    pub name: String,
}

/// Construction-stage object output; handlers cannot produce it until storage lands.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminHarnessOutput {}

fn unsupported(operation: &'static str) -> rmcp::ErrorData {
    AdminHarnessToolError::Unsupported { operation }.into()
}

#[tool_router(router = admin_harnesses_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Advertises harness upsert; persistence lands in HG-HS2.
    #[tool(
        name = "hylla_admin_harness_upsert",
        description = "Orch-only: validates and upserts one caller-supplied harness profile."
    )]
    async fn hylla_admin_harness_upsert_tool(
        &self,
        Parameters(_params): Parameters<AdminHarnessUpsertParams>,
    ) -> Result<Json<AdminHarnessOutput>, rmcp::ErrorData> {
        Err(unsupported("upsert"))
    }

    /// Advertises harness listing; persistence lands in HG-HS2.
    #[tool(
        name = "hylla_admin_harness_list",
        description = "Orch-only: lists harness profiles with explicit truncation only."
    )]
    async fn hylla_admin_harness_list_tool(
        &self,
        Parameters(_params): Parameters<AdminHarnessListParams>,
    ) -> Result<Json<AdminHarnessOutput>, rmcp::ErrorData> {
        Err(unsupported("list"))
    }

    /// Advertises harness deletion; persistence lands in HG-HS2.
    #[tool(
        name = "hylla_admin_harness_delete",
        description = "Orch-only: deletes one harness profile by name."
    )]
    async fn hylla_admin_harness_delete_tool(
        &self,
        Parameters(_params): Parameters<AdminHarnessDeleteParams>,
    ) -> Result<Json<AdminHarnessOutput>, rmcp::ErrorData> {
        Err(unsupported("delete"))
    }
}
