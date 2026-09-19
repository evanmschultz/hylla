//! `hylla_admin_workflow_{upsert,get,list}` — construction-stage orchestrator
//! MCP surface for workflow declarations.

use std::collections::BTreeMap;

use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::HyllaServer;

/// Why an admin workflow call failed, as the caller must branch on it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminWorkflowToolError {
    /// The operation is routed and advertised, but its ordered storage leaf has
    /// not supplied behavior yet.
    #[error(
        "admin workflow operation `{operation}` is not supported until workflow storage is wired"
    )]
    Unsupported { operation: &'static str },
    /// No definition is declared under the id. Distinct from an unwired store, so
    /// a caller never reads an absent row as a broken server.
    #[error("no workflow declared under id {id:?}")]
    NotFound { id: String },
    /// No `settings.db` is wired, or it refused the read.
    #[error(transparent)]
    Settings(#[from] crate::tools::settings::SettingsModelToolError),
}

impl From<hylla_settings::SettingsError> for AdminWorkflowToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        Self::Settings(err.into())
    }
}

impl From<AdminWorkflowToolError> for rmcp::ErrorData {
    fn from(err: AdminWorkflowToolError) -> Self {
        let message = err.to_string();
        match err {
            AdminWorkflowToolError::Unsupported { operation } => rmcp::ErrorData::internal_error(
                message,
                Some(serde_json::json!({
                    "hylla_error": "admin-storage-unsupported",
                    "family": "workflow",
                    "operation": operation,
                })),
            ),
            AdminWorkflowToolError::NotFound { id } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "workflow-not-found",
                    "id": id,
                })),
            ),
            AdminWorkflowToolError::Settings(inner) => inner.into(),
        }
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

/// One stored workflow declaration, as persisted.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminWorkflowGetOutput {
    /// Stable workflow id.
    pub id: String,
    /// Human-facing name.
    pub name: String,
    /// Definition-format schema version the row carries.
    pub schema_version: i64,
    /// The stored declaration body, unmodified.
    pub definition: Value,
}

fn unsupported(operation: &'static str) -> rmcp::ErrorData {
    AdminWorkflowToolError::Unsupported { operation }.into()
}

impl HyllaServer {
    /// Reads the row verbatim: this crate cannot see the workflow DAG type, so
    /// validation belongs to whoever runs the declaration.
    async fn run_admin_workflow_get(
        &self,
        params: AdminWorkflowGetParams,
    ) -> Result<AdminWorkflowGetOutput, AdminWorkflowToolError> {
        let db = self.settings_db()?;
        let row = db
            .workflow_get(&params.id)
            .await?
            .ok_or(AdminWorkflowToolError::NotFound { id: params.id })?;
        Ok(AdminWorkflowGetOutput {
            id: row.id,
            name: row.name,
            schema_version: row.schema_version,
            definition: row.definition,
        })
    }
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

    /// Returns one stored workflow declaration; an undeclared id is a typed refusal.
    #[tool(
        name = "hylla_admin_workflow_get",
        description = "Orch-only: fetches one validated workflow declaration by id."
    )]
    async fn hylla_admin_workflow_get_tool(
        &self,
        Parameters(params): Parameters<AdminWorkflowGetParams>,
    ) -> Result<Json<AdminWorkflowGetOutput>, rmcp::ErrorData> {
        self.run_admin_workflow_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_settings::SettingsDb;
    use hylla_storage_libsql::LibsqlStorage;

    use super::*;
    use crate::ScopeBinding;

    async fn orch_server(settings: SettingsDb) -> HyllaServer {
        let storage = LibsqlStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)).with_settings(settings)
    }

    #[tokio::test]
    async fn get_returns_the_stored_row_verbatim() {
        let settings = SettingsDb::open_in_memory().await.expect("open settings");
        let body = serde_json::json!({"id": "wf", "graph": {"nodes": []}});
        settings
            .workflow_upsert("wf", "Workflow", 3, &body)
            .await
            .expect("upsert");
        let got = orch_server(settings)
            .await
            .run_admin_workflow_get(AdminWorkflowGetParams { id: "wf".into() })
            .await
            .expect("get");
        assert_eq!(
            (got.id.as_str(), got.name.as_str(), got.schema_version),
            ("wf", "Workflow", 3)
        );
        assert_eq!(got.definition, body);
    }

    #[tokio::test]
    async fn get_of_an_undeclared_id_is_typed_not_found() {
        let settings = SettingsDb::open_in_memory().await.expect("open settings");
        let err = orch_server(settings)
            .await
            .run_admin_workflow_get(AdminWorkflowGetParams {
                id: "absent".into(),
            })
            .await
            .expect_err("absent id");
        assert!(
            matches!(&err, AdminWorkflowToolError::NotFound { id } if id == "absent"),
            "{err:?}"
        );
        let wire = rmcp::ErrorData::from(err);
        assert_eq!(
            wire.data.as_ref().and_then(|d| d.get("hylla_error")),
            Some(&serde_json::json!("workflow-not-found"))
        );
    }
}
