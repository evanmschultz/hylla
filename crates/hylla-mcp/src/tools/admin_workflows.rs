//! `hylla_admin_workflow_{upsert,get,list}` — orchestrator MCP surface for
//! workflow declarations over the `settings.db` definition registry.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//!
//! The DAG itself is NOT validated here: this crate cannot see the workflow
//! type, so whoever RUNS the declaration owns that. What is enforced is the
//! identity the row is keyed and versioned by.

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
    /// The declaration body does not carry the identity columns the row is keyed
    /// and versioned by. Refused rather than defaulted: a substituted id or
    /// version would file the definition where nobody asked for it.
    #[error("workflow declaration field {field} is missing or not a {expected}")]
    InvalidDefinition {
        /// The definition field that was missing or ill-typed.
        field: &'static str,
        /// The JSON type the field owes.
        expected: &'static str,
    },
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
            AdminWorkflowToolError::InvalidDefinition { field, expected } => {
                rmcp::ErrorData::invalid_params(
                    message,
                    Some(serde_json::json!({
                        "hylla_error": "workflow-definition-invalid",
                        "field": field,
                        "expected": expected,
                    })),
                )
            }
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

/// The exact id a write landed on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminWorkflowUpsertOutput {
    /// Stable workflow id the write resolved to.
    pub id: String,
    /// Human-facing name the declaration carried.
    pub name: String,
    /// Definition-format schema version the declaration carried.
    pub schema_version: i64,
}

/// One row of the listing: identity only.
///
/// The definition BODY is deliberately absent — a drained list of full DAG
/// bodies is unbounded output nobody asked for; `hylla_admin_workflow_get`
/// fetches one body by id.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminWorkflowListRow {
    /// Stable workflow id.
    pub id: String,
    /// Human-facing name.
    pub name: String,
    /// Definition-format schema version the row carries.
    pub schema_version: i64,
}

/// The stored declarations, with truncation REPORTED rather than silent.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminWorkflowListOutput {
    /// Stored declarations, ascending by id.
    pub workflows: Vec<AdminWorkflowListRow>,
    /// Whether an explicit `limit` cut the listing short.
    pub truncated: bool,
}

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

/// Reads one identity column out of the declaration body.
///
/// The body is the single source of these three: storing them as separate
/// parameters would let the row's key disagree with the definition a runner
/// reads, and one of the two would then be a lie.
fn required_str<'a>(
    definition: &'a BTreeMap<String, Value>,
    field: &'static str,
) -> Result<&'a str, AdminWorkflowToolError> {
    definition
        .get(field)
        .and_then(Value::as_str)
        .ok_or(AdminWorkflowToolError::InvalidDefinition {
            field,
            expected: "string",
        })
}

impl HyllaServer {
    /// Persists the declaration VERBATIM, keyed by the identity it carries.
    ///
    /// This crate cannot see the workflow DAG type, so the DAG is not validated
    /// here — whoever runs the declaration owns that, exactly as the get arm
    /// documents for reads.
    async fn run_admin_workflow_upsert(
        &self,
        params: AdminWorkflowUpsertParams,
    ) -> Result<AdminWorkflowUpsertOutput, AdminWorkflowToolError> {
        let definition = params.definition;
        let id = required_str(&definition, "id")?.to_owned();
        let name = required_str(&definition, "name")?.to_owned();
        let schema_version = definition
            .get("schema_version")
            .and_then(Value::as_i64)
            .ok_or(AdminWorkflowToolError::InvalidDefinition {
                field: "schema_version",
                expected: "integer",
            })?;

        let body = Value::Object(definition.into_iter().collect());
        self.settings_db()?
            .workflow_upsert(&id, &name, schema_version, &body)
            .await?;
        Ok(AdminWorkflowUpsertOutput {
            id,
            name,
            schema_version,
        })
    }

    async fn run_admin_workflow_list(
        &self,
        params: AdminWorkflowListParams,
    ) -> Result<AdminWorkflowListOutput, AdminWorkflowToolError> {
        let limit = params.limit.map(|n| n as usize);
        let listing = self.settings_db()?.workflow_list(limit).await?;
        Ok(AdminWorkflowListOutput {
            workflows: listing
                .items
                .into_iter()
                .map(|row| AdminWorkflowListRow {
                    id: row.id,
                    name: row.name,
                    schema_version: row.schema_version,
                })
                .collect(),
            truncated: listing.truncated,
        })
    }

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
    /// Declares or replaces one workflow, keyed by the id its body carries.
    #[tool(
        name = "hylla_admin_workflow_upsert",
        description = "Orch-only: upserts a caller-supplied workflow declaration, keyed by the \
                       id, name and schema_version its body carries."
    )]
    async fn hylla_admin_workflow_upsert_tool(
        &self,
        Parameters(params): Parameters<AdminWorkflowUpsertParams>,
    ) -> Result<Json<AdminWorkflowUpsertOutput>, rmcp::ErrorData> {
        self.run_admin_workflow_upsert(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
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

    /// Lists declared workflows by identity, reporting any truncation.
    #[tool(
        name = "hylla_admin_workflow_list",
        description = "Orch-only: lists declared workflow identities with explicit truncation \
                       only. Fetch a definition body with hylla_admin_workflow_get."
    )]
    async fn hylla_admin_workflow_list_tool(
        &self,
        Parameters(params): Parameters<AdminWorkflowListParams>,
    ) -> Result<Json<AdminWorkflowListOutput>, rmcp::ErrorData> {
        self.run_admin_workflow_list(params)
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

    async fn orch_server(settings: SettingsDb) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open storage");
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
