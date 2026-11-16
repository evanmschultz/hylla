//! `hylla_admin_declared_run_{upsert,get,list,delete}` — orchestrator MCP
//! surface for the runs a user or a workflow declares by name, over the
//! `settings.db` declared-run rows.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//! Every rule an entry must follow is the storage leaf's; this surface lowers
//! the wire shape, makes one call, and carries the refusal out by its own tag.

use hylla_settings::{DeclaredRun, DeclaredRunRow};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Why an admin declared-run call failed, as the caller must branch on it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminDeclaredRunToolError {
    /// The name is blank, or has leading or trailing whitespace.
    #[error("declared run name is not usable: {reason}")]
    InvalidName {
        /// Which half of the rule the name broke.
        reason: &'static str,
    },
    /// The argv is empty, or its program is blank.
    #[error("declared run argv is not usable: {reason}")]
    InvalidArgv {
        /// What is wrong with it.
        reason: &'static str,
    },
    /// Another declared run already has the name.
    #[error("a declared run named {name:?} already exists")]
    NameTaken {
        /// The name the write asked for.
        name: String,
    },
    /// No declared run has the id.
    #[error("no declared run has id {id:?}")]
    UnknownId {
        /// The id the call named.
        id: String,
    },
    /// A get named neither an id nor a name, or both.
    #[error("give exactly one of id or name")]
    InvalidKey,
    /// No `settings.db` is wired, or it refused the operation.
    #[error(transparent)]
    Settings(#[from] crate::tools::settings::SettingsModelToolError),
}

/// Intercepts the declared-run refusals so they stay branchable at the wire
/// rather than collapsing into the generic settings arm.
impl From<hylla_settings::SettingsError> for AdminDeclaredRunToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        match err {
            hylla_settings::SettingsError::InvalidDeclaredRunName { reason } => {
                Self::InvalidName { reason }
            }
            hylla_settings::SettingsError::InvalidDeclaredRunArgv { reason } => {
                Self::InvalidArgv { reason }
            }
            hylla_settings::SettingsError::DeclaredRunNameTaken { name } => {
                Self::NameTaken { name }
            }
            hylla_settings::SettingsError::DeclaredRunNotFound { id } => Self::UnknownId { id },
            other => Self::Settings(other.into()),
        }
    }
}

impl From<AdminDeclaredRunToolError> for rmcp::ErrorData {
    fn from(err: AdminDeclaredRunToolError) -> Self {
        let message = err.to_string();
        match err {
            AdminDeclaredRunToolError::InvalidName { reason } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-declared-run-name",
                    "reason": reason,
                })),
            ),
            AdminDeclaredRunToolError::InvalidArgv { reason } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-declared-run-argv",
                    "reason": reason,
                })),
            ),
            AdminDeclaredRunToolError::NameTaken { name } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "declared-run-name-taken",
                    "name": name,
                })),
            ),
            AdminDeclaredRunToolError::UnknownId { id } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "unknown-declared-run",
                    "id": id,
                })),
            ),
            AdminDeclaredRunToolError::InvalidKey => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({ "hylla_error": "invalid-declared-run-key" })),
            ),
            AdminDeclaredRunToolError::Settings(inner) => inner.into(),
        }
    }
}

/// Caller-supplied declared run. Every field is required: the write replaces
/// the entry, so a default would silently clear what is stored.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeclaredRunWire {
    /// The name the run is found by: unique, not blank, not padded.
    pub name: String,
    /// The program, then its arguments, such as `["cargo", "test"]`. Never
    /// split by a shell. Not empty, and the program is not blank.
    pub argv: Vec<String>,
    /// The rule for the folder the run works in, stored as written.
    pub folder_rule: String,
}

impl DeclaredRunWire {
    /// Lowers the wire declaration onto the store's.
    fn lower(self) -> DeclaredRun {
        DeclaredRun {
            name: self.name,
            argv: self.argv,
            folder_rule: self.folder_rule,
        }
    }
}

/// One stored declared run.
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeclaredRunOutput {
    /// The id Hylla made at create. It never changes.
    pub id: String,
    /// The name the run is found by.
    pub name: String,
    /// The program, then its arguments.
    pub argv: Vec<String>,
    /// The rule for the folder the run works in.
    pub folder_rule: String,
}

impl From<DeclaredRunRow> for DeclaredRunOutput {
    fn from(row: DeclaredRunRow) -> Self {
        let d = row.declaration;
        Self {
            id: row.id,
            name: d.name,
            argv: d.argv,
            folder_rule: d.folder_rule,
        }
    }
}

/// Creates an entry when `id` is absent; replaces the entry `id` names otherwise.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminDeclaredRunUpsertParams {
    /// The id of the entry to replace; omitted creates a new entry.
    #[serde(default)]
    pub id: Option<String>,
    /// The complete declaration.
    pub declared_run: DeclaredRunWire,
}

/// Selects one entry by exactly one of its id or its name.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminDeclaredRunGetParams {
    /// The entry's id.
    #[serde(default)]
    pub id: Option<String>,
    /// The entry's name.
    #[serde(default)]
    pub name: Option<String>,
}

/// Requests a listing; omission means fully drained.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminDeclaredRunListParams {
    /// Explicit truncation limit; omitted means every entry.
    pub limit: Option<u32>,
}

/// Selects one entry for deletion.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminDeclaredRunDeleteParams {
    /// The id of the entry to delete.
    pub id: String,
}

/// The entry as the write left it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminDeclaredRunUpsertOutput {
    /// The stored entry, with its id.
    pub declared_run: DeclaredRunOutput,
}

/// The entry a get found, if any.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminDeclaredRunGetOutput {
    /// The stored entry; absent when none matches.
    pub declared_run: Option<DeclaredRunOutput>,
}

/// The stored entries, with truncation REPORTED rather than silent.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminDeclaredRunListOutput {
    /// Stored entries, ascending by name.
    pub declared_runs: Vec<DeclaredRunOutput>,
    /// Whether an explicit `limit` cut the listing short.
    pub truncated: bool,
}

/// Outcome of a delete, distinguishing a removed row from an absent one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminDeclaredRunDeleteOutput {
    /// The id the delete targeted.
    pub id: String,
    /// Whether a row was actually removed.
    pub deleted: bool,
}

impl HyllaServer {
    async fn run_admin_declared_run_upsert(
        &self,
        params: AdminDeclaredRunUpsertParams,
    ) -> Result<AdminDeclaredRunUpsertOutput, AdminDeclaredRunToolError> {
        let declaration = params.declared_run.lower();
        let row = self
            .settings_db()?
            .declared_run_upsert(params.id.as_deref(), &declaration)
            .await?;
        Ok(AdminDeclaredRunUpsertOutput {
            declared_run: row.into(),
        })
    }

    async fn run_admin_declared_run_get(
        &self,
        params: AdminDeclaredRunGetParams,
    ) -> Result<AdminDeclaredRunGetOutput, AdminDeclaredRunToolError> {
        let db = self.settings_db()?;
        let row = match (params.id, params.name) {
            (Some(id), None) => db.declared_run_get(&id).await?,
            (None, Some(name)) => db.declared_run_get_by_name(&name).await?,
            _ => return Err(AdminDeclaredRunToolError::InvalidKey),
        };
        Ok(AdminDeclaredRunGetOutput {
            declared_run: row.map(Into::into),
        })
    }

    async fn run_admin_declared_run_list(
        &self,
        params: AdminDeclaredRunListParams,
    ) -> Result<AdminDeclaredRunListOutput, AdminDeclaredRunToolError> {
        let limit = params.limit.map(|n| n as usize);
        let listing = self.settings_db()?.declared_run_list(limit).await?;
        Ok(AdminDeclaredRunListOutput {
            declared_runs: listing.items.into_iter().map(Into::into).collect(),
            truncated: listing.truncated,
        })
    }

    async fn run_admin_declared_run_delete(
        &self,
        params: AdminDeclaredRunDeleteParams,
    ) -> Result<AdminDeclaredRunDeleteOutput, AdminDeclaredRunToolError> {
        let deleted = self.settings_db()?.declared_run_delete(&params.id).await?;
        Ok(AdminDeclaredRunDeleteOutput {
            id: params.id,
            deleted,
        })
    }
}

#[tool_router(router = admin_declared_runs_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Creates or replaces one declared run.
    #[tool(
        name = "hylla_admin_declared_run_upsert",
        description = "Orch-only: creates one declared run, or replaces the one its id names. \
                       argv is the program, then its arguments, never split by a shell; \
                       it is not empty and the program is not blank. \
                       folder_rule is stored as written. Nothing runs yet."
    )]
    async fn hylla_admin_declared_run_upsert_tool(
        &self,
        Parameters(params): Parameters<AdminDeclaredRunUpsertParams>,
    ) -> Result<Json<AdminDeclaredRunUpsertOutput>, rmcp::ErrorData> {
        self.run_admin_declared_run_upsert(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Fetches one declared run by id or by name.
    #[tool(
        name = "hylla_admin_declared_run_get",
        description = "Orch-only: fetches one declared run by its id or by its name."
    )]
    async fn hylla_admin_declared_run_get_tool(
        &self,
        Parameters(params): Parameters<AdminDeclaredRunGetParams>,
    ) -> Result<Json<AdminDeclaredRunGetOutput>, rmcp::ErrorData> {
        self.run_admin_declared_run_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists stored declared runs, reporting any truncation an explicit limit made.
    #[tool(
        name = "hylla_admin_declared_run_list",
        description = "Orch-only: lists declared runs with explicit truncation only."
    )]
    async fn hylla_admin_declared_run_list_tool(
        &self,
        Parameters(params): Parameters<AdminDeclaredRunListParams>,
    ) -> Result<Json<AdminDeclaredRunListOutput>, rmcp::ErrorData> {
        self.run_admin_declared_run_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Deletes one declared run, reporting whether a row existed.
    #[tool(
        name = "hylla_admin_declared_run_delete",
        description = "Orch-only: deletes one declared run by its id."
    )]
    async fn hylla_admin_declared_run_delete_tool(
        &self,
        Parameters(params): Parameters<AdminDeclaredRunDeleteParams>,
    ) -> Result<Json<AdminDeclaredRunDeleteOutput>, rmcp::ErrorData> {
        self.run_admin_declared_run_delete(params)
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
        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)).with_settings(settings)
    }

    fn wire(name: &str, argv: serde_json::Value) -> DeclaredRunWire {
        serde_json::from_value(serde_json::json!({
            "name": name,
            "argv": argv,
            "folder_rule": "the asked folder",
        }))
        .expect("a complete declaration parses")
    }

    /// The four tools round-trip one entry through the store: create makes the
    /// id, both gets and the list find it, an update keeps the id and changes
    /// argv, and a delete leaves nothing to get; a second delete answers false.
    #[tokio::test]
    async fn the_tools_round_trip_a_declared_run() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;
        let created = server
            .run_admin_declared_run_upsert(AdminDeclaredRunUpsertParams {
                id: None,
                declared_run: wire("settings-tests", serde_json::json!(["cargo", "test"])),
            })
            .await
            .expect("create")
            .declared_run;
        assert_eq!(created.name, "settings-tests");
        assert_eq!(created.argv, ["cargo", "test"]);
        assert_eq!(created.folder_rule, "the asked folder");

        let by_id = server
            .run_admin_declared_run_get(AdminDeclaredRunGetParams {
                id: Some(created.id.clone()),
                name: None,
            })
            .await
            .expect("get by id")
            .declared_run
            .expect("found by id");
        assert_eq!(by_id.name, "settings-tests");
        let by_name = server
            .run_admin_declared_run_get(AdminDeclaredRunGetParams {
                id: None,
                name: Some("settings-tests".to_owned()),
            })
            .await
            .expect("get by name")
            .declared_run
            .expect("found by name");
        assert_eq!(by_name.id, created.id);

        let listed = server
            .run_admin_declared_run_list(AdminDeclaredRunListParams { limit: None })
            .await
            .expect("list");
        assert_eq!(listed.declared_runs.len(), 1);
        assert!(!listed.truncated);

        server
            .run_admin_declared_run_upsert(AdminDeclaredRunUpsertParams {
                id: None,
                declared_run: wire("other-tests", serde_json::json!(["cargo"])),
            })
            .await
            .expect("create a second");
        let cut = server
            .run_admin_declared_run_list(AdminDeclaredRunListParams { limit: Some(1) })
            .await
            .expect("list with a limit");
        let names: Vec<&str> = cut.declared_runs.iter().map(|r| r.name.as_str()).collect();
        assert_eq!(names, ["other-tests"], "the limit keeps the first by name");
        assert!(cut.truncated, "a limit that cut a row must say so");

        let changed = server
            .run_admin_declared_run_upsert(AdminDeclaredRunUpsertParams {
                id: Some(created.id.clone()),
                declared_run: wire("settings-tests", serde_json::json!(["cargo", "check"])),
            })
            .await
            .expect("update")
            .declared_run;
        assert_eq!(changed.id, created.id, "an update keeps the id");
        assert_eq!(changed.argv, ["cargo", "check"]);

        let deleted = server
            .run_admin_declared_run_delete(AdminDeclaredRunDeleteParams {
                id: created.id.clone(),
            })
            .await
            .expect("delete");
        assert!(deleted.deleted);
        let gone = server
            .run_admin_declared_run_get(AdminDeclaredRunGetParams {
                id: Some(created.id.clone()),
                name: None,
            })
            .await
            .expect("get after delete");
        assert!(gone.declared_run.is_none());
        let again = server
            .run_admin_declared_run_delete(AdminDeclaredRunDeleteParams { id: created.id })
            .await
            .expect("a delete of a missing id is no error");
        assert!(!again.deleted);
    }

    /// Each store refusal reaches the wire as invalid params with its own tag
    /// and what it refused, and writes nothing.
    #[tokio::test]
    async fn each_refusal_carries_its_own_tag() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;

        for (argv, reason) in [
            (serde_json::json!([]), "empty"),
            (serde_json::json!([""]), "blank program"),
        ] {
            let err: rmcp::ErrorData = server
                .run_admin_declared_run_upsert(AdminDeclaredRunUpsertParams {
                    id: None,
                    declared_run: wire("settings-tests", argv),
                })
                .await
                .expect_err("an argv with nothing to run must refuse")
                .into();
            assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            let data = err.data.as_ref().expect("data");
            assert_eq!(data["hylla_error"], "invalid-declared-run-argv", "{err:?}");
            assert_eq!(data["reason"], reason, "{err:?}");
        }
        let err: rmcp::ErrorData = server
            .run_admin_declared_run_upsert(AdminDeclaredRunUpsertParams {
                id: None,
                declared_run: wire(" padded", serde_json::json!(["cargo"])),
            })
            .await
            .expect_err("a padded name must refuse")
            .into();
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "invalid-declared-run-name", "{err:?}");
        assert!(
            db.declared_run_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );

        server
            .run_admin_declared_run_upsert(AdminDeclaredRunUpsertParams {
                id: None,
                declared_run: wire("settings-tests", serde_json::json!(["cargo"])),
            })
            .await
            .expect("control: a usable entry is stored");
        let taken: rmcp::ErrorData = server
            .run_admin_declared_run_upsert(AdminDeclaredRunUpsertParams {
                id: None,
                declared_run: wire("settings-tests", serde_json::json!(["cargo"])),
            })
            .await
            .expect_err("a taken name must refuse")
            .into();
        let data = taken.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "declared-run-name-taken", "{taken:?}");
        assert_eq!(data["name"], "settings-tests", "{taken:?}");

        let unknown = "00000000-0000-4000-8000-000000000000";
        let missing: rmcp::ErrorData = server
            .run_admin_declared_run_upsert(AdminDeclaredRunUpsertParams {
                id: Some(unknown.to_owned()),
                declared_run: wire("fresh-name", serde_json::json!(["cargo"])),
            })
            .await
            .expect_err("an unknown id must refuse")
            .into();
        let data = missing.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "unknown-declared-run", "{missing:?}");
        assert_eq!(data["id"], unknown, "{missing:?}");

        let both: rmcp::ErrorData = server
            .run_admin_declared_run_get(AdminDeclaredRunGetParams {
                id: Some(unknown.to_owned()),
                name: Some("settings-tests".to_owned()),
            })
            .await
            .expect_err("a get with both keys must refuse")
            .into();
        let data = both.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "invalid-declared-run-key", "{both:?}");
        assert_eq!(
            db.declared_run_list(None).await.expect("list").items.len(),
            1
        );
    }
}
