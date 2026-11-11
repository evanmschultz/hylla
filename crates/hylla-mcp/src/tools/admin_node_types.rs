//! `hylla_admin_node_type_{upsert,list,delete}` — orchestrator MCP surface for
//! the STORED layer of the raw-to-semantic node-type taxonomy.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//!
//! Without this family the stored layer is writable only by an embedding host,
//! which makes the taxonomy compiled for every actual user — the shape §1
//! forbids. A row here is honoured by the running process on its next
//! resolution.
//!
//! The listing is the STORED layer alone, never the resolved union: an operator
//! editing an override has to be able to see which kinds carry one, and a
//! listing that folded in the shipped layer could not tell an override from a
//! default.

use hylla_config::{NodeType, RequiredPrompt};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Why an admin node-type call failed, as the caller must branch on it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminNodeTypeToolError {
    /// No `settings.db` is wired, or it refused the operation — a blank half
    /// included, which the store refuses before writing a row.
    #[error(transparent)]
    Settings(#[from] crate::tools::settings::SettingsModelToolError),
}

impl From<hylla_settings::SettingsError> for AdminNodeTypeToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        Self::Settings(err.into())
    }
}

impl From<AdminNodeTypeToolError> for rmcp::ErrorData {
    fn from(err: AdminNodeTypeToolError) -> Self {
        match err {
            AdminNodeTypeToolError::Settings(inner) => inner.into(),
        }
    }
}

/// One `(action, registry key)` a kind requires a prompt body at.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminRequiredPrompt {
    /// The action a body is required for, e.g. `summarize`.
    pub action: String,
    /// The registry key the body is filed under, e.g. `code.function`.
    pub key: String,
}

/// Declares one raw ingest kind, replacing any earlier stored declaration.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminNodeTypeUpsertParams {
    /// The RAW kind ingest mints, e.g. `code.function_item`.
    pub raw: String,
    /// The language-neutral name this kind maps onto.
    pub semantic: String,
    /// Every coordinate this kind requires a prompt body at. EMPTY declares the
    /// kind graph-only: it is never summarized and never offered a prompt.
    pub required: Vec<AdminRequiredPrompt>,
}

/// Selects one stored declaration by its raw kind.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminNodeTypeKeyParams {
    /// The RAW kind the stored row is keyed on.
    pub raw: String,
}

/// Lists the stored layer. No selector: the stored layer is the overrides an
/// operator wrote, and an operator who cannot see all of them cannot tell which
/// kinds are still on a lower layer.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminNodeTypeListParams {}

/// One stored declaration.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminNodeTypeRow {
    /// The RAW kind the row is keyed on.
    pub raw: String,
    /// The language-neutral name it maps onto.
    pub semantic: String,
    /// Every coordinate it requires a prompt body at.
    pub required: Vec<AdminRequiredPrompt>,
}

/// The stored declarations, ascending by raw kind.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminNodeTypeListOutput {
    /// Stored declarations. The STORED layer only, never the resolved union.
    pub node_types: Vec<AdminNodeTypeRow>,
}

/// The key a write landed on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminNodeTypeKeyOutput {
    /// The RAW kind the row is keyed on.
    pub raw: String,
}

/// Outcome of a delete, distinguishing a removed row from an absent one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminNodeTypeDeleteOutput {
    /// The RAW kind the delete targeted.
    pub raw: String,
    /// Whether a row was actually removed.
    pub deleted: bool,
}

impl HyllaServer {
    async fn run_admin_node_type_upsert(
        &self,
        params: AdminNodeTypeUpsertParams,
    ) -> Result<AdminNodeTypeKeyOutput, AdminNodeTypeToolError> {
        let declared = NodeType {
            semantic: params.semantic,
            required: params
                .required
                .into_iter()
                .map(|r| RequiredPrompt {
                    action: r.action,
                    key: r.key,
                })
                .collect(),
        };
        self.settings_db()?
            .prompt_node_type_upsert(&params.raw, &declared)
            .await?;
        Ok(AdminNodeTypeKeyOutput { raw: params.raw })
    }

    async fn run_admin_node_type_list(
        &self,
        _params: AdminNodeTypeListParams,
    ) -> Result<AdminNodeTypeListOutput, AdminNodeTypeToolError> {
        let stored = self.settings_db()?.prompt_node_types().await?;
        Ok(AdminNodeTypeListOutput {
            node_types: stored
                .into_iter()
                .map(|(raw, node_type)| AdminNodeTypeRow {
                    raw,
                    semantic: node_type.semantic,
                    required: node_type
                        .required
                        .into_iter()
                        .map(|r| AdminRequiredPrompt {
                            action: r.action,
                            key: r.key,
                        })
                        .collect(),
                })
                .collect(),
        })
    }

    async fn run_admin_node_type_delete(
        &self,
        params: AdminNodeTypeKeyParams,
    ) -> Result<AdminNodeTypeDeleteOutput, AdminNodeTypeToolError> {
        let deleted = self
            .settings_db()?
            .prompt_node_type_delete(&params.raw)
            .await?;
        Ok(AdminNodeTypeDeleteOutput {
            raw: params.raw,
            deleted,
        })
    }
}

#[tool_router(router = admin_node_types_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Declares or replaces one stored node-type row.
    #[tool(
        name = "hylla_admin_node_type_upsert",
        description = "Orch-only: declares or replaces one raw node kind's stored prompt taxonomy \
                       entry."
    )]
    async fn hylla_admin_node_type_upsert_tool(
        &self,
        Parameters(params): Parameters<AdminNodeTypeUpsertParams>,
    ) -> Result<Json<AdminNodeTypeKeyOutput>, rmcp::ErrorData> {
        self.run_admin_node_type_upsert(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists the stored layer, drained.
    #[tool(
        name = "hylla_admin_node_type_list",
        description = "Orch-only: lists the stored node-type declarations, which are the operator's \
                       overrides and not the resolved taxonomy."
    )]
    async fn hylla_admin_node_type_list_tool(
        &self,
        Parameters(params): Parameters<AdminNodeTypeListParams>,
    ) -> Result<Json<AdminNodeTypeListOutput>, rmcp::ErrorData> {
        self.run_admin_node_type_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Removes one stored row, reporting whether one existed.
    #[tool(
        name = "hylla_admin_node_type_delete",
        description = "Orch-only: removes one raw node kind's stored prompt taxonomy entry, \
                       returning it to the file or shipped layer."
    )]
    async fn hylla_admin_node_type_delete_tool(
        &self,
        Parameters(params): Parameters<AdminNodeTypeKeyParams>,
    ) -> Result<Json<AdminNodeTypeDeleteOutput>, rmcp::ErrorData> {
        self.run_admin_node_type_delete(params)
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
    use crate::prompt_profile::Taxonomy;

    async fn orch_server(settings: SettingsDb) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)).with_settings(settings)
    }

    /// A stored row written THROUGH THE TOOL reaches the taxonomy the enrichment
    /// and ingest gates resolve against, and deleting it returns the kind to the
    /// shipped layer. The control is the shipped coordinate for the same kind:
    /// without it a declaration that did nothing would look identical.
    #[tokio::test]
    async fn a_row_written_through_the_tool_moves_the_kind_the_taxonomy_resolves() {
        const RAW: &str = "code.function_item";
        let db = SettingsDb::open_in_memory()
            .await
            .expect("in-memory settings.db");
        let server = orch_server(db.clone()).await;

        let shipped = Taxonomy::shipped()
            .expect("the shipped taxonomy reads")
            .required_coordinate_for_kind(RAW, "summarize")
            .expect("resolves")
            .expect("a function is summarized");
        assert_ne!(shipped.0, "operator.function");

        server
            .run_admin_node_type_upsert(AdminNodeTypeUpsertParams {
                raw: RAW.to_owned(),
                semantic: "operator-fn".to_owned(),
                required: vec![AdminRequiredPrompt {
                    action: "summarize".to_owned(),
                    key: "operator.function".to_owned(),
                }],
            })
            .await
            .expect("the tool writes the declaration");

        let listed = server
            .run_admin_node_type_list(AdminNodeTypeListParams {})
            .await
            .expect("the tool lists the stored layer");
        assert_eq!(listed.node_types.len(), 1);
        assert_eq!(listed.node_types[0].raw, RAW);

        assert_eq!(
            Taxonomy::resolve(Some(&db))
                .await
                .expect("every layer reads")
                .required_coordinate_for_kind(RAW, "summarize")
                .expect("resolves"),
            Some(("operator.function".to_owned(), "summarize".to_owned())),
            "the tool's row did not reach the taxonomy"
        );

        let removed = server
            .run_admin_node_type_delete(AdminNodeTypeKeyParams {
                raw: RAW.to_owned(),
            })
            .await
            .expect("the tool deletes");
        assert!(removed.deleted);
        assert_eq!(
            Taxonomy::resolve(Some(&db))
                .await
                .expect("every layer reads")
                .required_coordinate_for_kind(RAW, "summarize")
                .expect("resolves"),
            Some(shipped),
            "deleting the override did not return the kind to the shipped layer"
        );
    }

    /// A blank half is refused at the tool because the store refuses it, so the
    /// surface cannot mint a coordinate nothing can be filed under.
    ///
    /// AND IT IS THE CALLER'S FAULT ON THE WIRE. A blank half is the caller's
    /// own declaration; an internal error tells them the server broke and sends
    /// them to file a bug about their own input. The control is an unwired
    /// server, whose refusal IS the server's and must stay internal — without it
    /// a route that answered `invalid_params` to everything would pass.
    #[tokio::test]
    async fn a_blank_half_is_refused_through_the_tool_as_the_callers_fault_and_writes_no_row() {
        let db = SettingsDb::open_in_memory()
            .await
            .expect("in-memory settings.db");
        let server = orch_server(db.clone()).await;
        let blank = || AdminNodeTypeUpsertParams {
            raw: "code.x".to_owned(),
            semantic: "   ".to_owned(),
            required: vec![],
        };

        let err = server
            .run_admin_node_type_upsert(blank())
            .await
            .expect_err("a blank semantic half names no coordinate");

        let wire: rmcp::ErrorData = err.into();
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "a blank declaration was reported as a server fault: {wire:?}"
        );

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let unwired = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let server_fault: rmcp::ErrorData = unwired
            .run_admin_node_type_upsert(blank())
            .await
            .expect_err("no settings.db is wired")
            .into();
        assert_eq!(
            server_fault.code,
            rmcp::model::ErrorCode::INTERNAL_ERROR,
            "the control must stay a server fault, or the assertion above proves nothing"
        );

        assert!(
            db.prompt_node_types().await.expect("read").is_empty(),
            "a refused declaration still wrote a row"
        );
    }
}
