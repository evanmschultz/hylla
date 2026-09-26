//! `hylla_admin_harness_{upsert,list,delete}` — orchestrator MCP surface for
//! harness declarations over the `settings.db` profile registry.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//!
//! SECRETS: the storage leaf refuses a declared env VALUE and this surface
//! carries that refusal out NAMING THE VARIABLES ONLY. The `env` map stays on
//! the wire type deliberately — a caller that sends one is told, by name, that
//! the value belongs in the environment, where a silently dropped field would
//! leave it believing the value persisted.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use hylla_settings::{ApiAuthMode, HarnessProfile, OutputMode};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use time::OffsetDateTime;

use crate::HyllaServer;

/// Why an admin harness call failed, as the caller must branch on it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminHarnessToolError {
    /// A declared mode token is not one this build admits. Distinct from a
    /// corrupt stored row: the caller can fix this one by re-declaring.
    #[error("harness field {field} does not admit the declared value")]
    InvalidMode {
        /// The field whose token was refused. The VALUE is deliberately absent:
        /// it is caller content and has no place in a diagnostic.
        field: &'static str,
    },
    /// The declaration carries env VALUES, which never reach disk.
    #[error("harness profile {name:?} cannot persist env values; offending names: {names:?}")]
    EnvValues {
        /// The offending profile's name.
        name: String,
        /// NAMES of the populated entries. Values deliberately omitted.
        names: Vec<String>,
    },
    /// No `settings.db` is wired, or it refused the operation.
    #[error(transparent)]
    Settings(#[from] crate::tools::settings::SettingsModelToolError),
}

/// Intercepts the env-value refusal so it stays branchable at the wire, rather
/// than collapsing into the generic settings arm.
impl From<hylla_settings::SettingsError> for AdminHarnessToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        match err {
            hylla_settings::SettingsError::EnvValuesNotPersistable { name, names } => {
                Self::EnvValues { name, names }
            }
            other => Self::Settings(other.into()),
        }
    }
}

impl From<AdminHarnessToolError> for rmcp::ErrorData {
    fn from(err: AdminHarnessToolError) -> Self {
        let message = err.to_string();
        match err {
            AdminHarnessToolError::InvalidMode { field } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-harness-mode",
                    "field": field,
                })),
            ),
            AdminHarnessToolError::EnvValues { name, names } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "harness-env-values-not-persistable",
                    "name": name,
                    "names": names,
                })),
            ),
            AdminHarnessToolError::Settings(inner) => inner.into(),
        }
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
    /// Variable NAMES the spawn passes from its environment, never values.
    /// Required, `[]` for none: the write replaces the row, so an omitted field
    /// would silently clear the pass-through.
    pub env_names: Vec<String>,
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

impl HarnessDeclarationWire {
    /// Lowers the wire declaration onto the stored row.
    ///
    /// `updated_at` is a placeholder: the repo owns the clock and re-stamps on
    /// every write, so a caller cannot backdate a declaration through here.
    fn lower(self) -> Result<HarnessProfile, AdminHarnessToolError> {
        Ok(HarnessProfile {
            name: self.name,
            argv: self.argv,
            env: self.env,
            env_names: self.env_names,
            cwd: self.cwd.map(Utf8PathBuf::from),
            config_dir: Utf8PathBuf::from(self.config_dir),
            mcp_seed: self.mcp_seed,
            output_mode: OutputMode::declared(&self.output_mode).ok_or(
                AdminHarnessToolError::InvalidMode {
                    field: "output_mode",
                },
            )?,
            timeout_ms: self.timeout_ms,
            api_auth_mode: ApiAuthMode::declared(&self.api_auth_mode).ok_or(
                AdminHarnessToolError::InvalidMode {
                    field: "api_auth_mode",
                },
            )?,
            api_key_env_var: self.api_key_env_var,
            api_base_url: self.api_base_url,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        })
    }
}

/// One stored harness profile, as persisted.
///
/// `env` is absent BY DESIGN: no value is ever stored, so a field here would
/// render an empty map that reads as "the declaration had none".
#[derive(Debug, Serialize, JsonSchema)]
pub struct HarnessProfileOutput {
    /// Primary-key profile name.
    pub name: String,
    /// Full argv exactly as declared.
    pub argv: Vec<String>,
    /// Variable NAMES the spawn passes from its environment.
    pub env_names: Vec<String>,
    /// Working directory; absent means per-run isolation.
    pub cwd: Option<String>,
    /// Config directory seeded for the harness.
    pub config_dir: String,
    /// The stored MCP seed declaration, if any.
    pub mcp_seed: Option<Value>,
    /// Stored stdout parse-mode token.
    pub output_mode: String,
    /// Per-run timeout in milliseconds.
    pub timeout_ms: u64,
    /// Stored authentication-mode token.
    pub api_auth_mode: String,
    /// Environment variable NAME holding an API key, never the value.
    pub api_key_env_var: Option<String>,
    /// API base URL override, if declared.
    pub api_base_url: Option<String>,
}

impl From<HarnessProfile> for HarnessProfileOutput {
    fn from(row: HarnessProfile) -> Self {
        Self {
            name: row.name,
            argv: row.argv,
            env_names: row.env_names,
            cwd: row.cwd.map(Utf8PathBuf::into_string),
            config_dir: row.config_dir.into_string(),
            mcp_seed: row.mcp_seed,
            output_mode: row.output_mode.as_str().to_owned(),
            timeout_ms: row.timeout_ms,
            api_auth_mode: row.api_auth_mode.as_str().to_owned(),
            api_key_env_var: row.api_key_env_var,
            api_base_url: row.api_base_url,
        }
    }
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

/// The exact key a write landed on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminHarnessNameOutput {
    /// Profile the write resolved to.
    pub name: String,
}

/// Outcome of a delete, distinguishing a removed row from an absent one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminHarnessDeleteOutput {
    /// Profile the delete resolved to.
    pub name: String,
    /// Whether a row was actually removed.
    pub deleted: bool,
}

/// The stored profiles, with truncation REPORTED rather than silent.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminHarnessListOutput {
    /// Stored profiles, ascending by name.
    pub profiles: Vec<HarnessProfileOutput>,
    /// Whether an explicit `limit` cut the listing short.
    pub truncated: bool,
}

impl HyllaServer {
    async fn run_admin_harness_upsert(
        &self,
        params: AdminHarnessUpsertParams,
    ) -> Result<AdminHarnessNameOutput, AdminHarnessToolError> {
        let profile = params.profile.lower()?;
        let name = profile.name.clone();
        self.settings_db()?.harness_upsert(&profile).await?;
        Ok(AdminHarnessNameOutput { name })
    }

    async fn run_admin_harness_list(
        &self,
        params: AdminHarnessListParams,
    ) -> Result<AdminHarnessListOutput, AdminHarnessToolError> {
        let limit = params.limit.map(|n| n as usize);
        let listing = self.settings_db()?.harness_list(limit).await?;
        Ok(AdminHarnessListOutput {
            profiles: listing.items.into_iter().map(Into::into).collect(),
            truncated: listing.truncated,
        })
    }

    async fn run_admin_harness_delete(
        &self,
        params: AdminHarnessDeleteParams,
    ) -> Result<AdminHarnessDeleteOutput, AdminHarnessToolError> {
        let deleted = self.settings_db()?.harness_delete(&params.name).await?;
        Ok(AdminHarnessDeleteOutput {
            name: params.name,
            deleted,
        })
    }
}

#[tool_router(router = admin_harnesses_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Declares or replaces one harness profile.
    #[tool(
        name = "hylla_admin_harness_upsert",
        description = "Orch-only: validates and upserts one caller-supplied harness profile. \
                       A declared env VALUE is refused by name; values are read from the \
                       environment at spawn time."
    )]
    async fn hylla_admin_harness_upsert_tool(
        &self,
        Parameters(params): Parameters<AdminHarnessUpsertParams>,
    ) -> Result<Json<AdminHarnessNameOutput>, rmcp::ErrorData> {
        self.run_admin_harness_upsert(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists stored profiles, reporting any truncation an explicit limit made.
    #[tool(
        name = "hylla_admin_harness_list",
        description = "Orch-only: lists harness profiles with explicit truncation only."
    )]
    async fn hylla_admin_harness_list_tool(
        &self,
        Parameters(params): Parameters<AdminHarnessListParams>,
    ) -> Result<Json<AdminHarnessListOutput>, rmcp::ErrorData> {
        self.run_admin_harness_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Retires one profile, reporting whether a row existed.
    #[tool(
        name = "hylla_admin_harness_delete",
        description = "Orch-only: deletes one harness profile by name."
    )]
    async fn hylla_admin_harness_delete_tool(
        &self,
        Parameters(params): Parameters<AdminHarnessDeleteParams>,
    ) -> Result<Json<AdminHarnessDeleteOutput>, rmcp::ErrorData> {
        self.run_admin_harness_delete(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}
