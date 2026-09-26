//! `hylla_admin_routes_{set,list}` — orchestrator MCP surface for agent-route
//! declarations over the `settings.db` route registry.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//!
//! SECRETS: `upstream_env_names` holds variable NAMES. The storage leaf refuses
//! an element that is not a canonical name ahead of serialization, and this
//! surface carries that refusal out naming the COLUMN and the POSITION — never
//! the rejected element, which may BE the pasted value.

use hylla_settings::AgentRouteRow;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use time::OffsetDateTime;

use crate::HyllaServer;

/// Why an admin routes call failed, as the caller must branch on it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminRouteToolError {
    /// The `agent_type` cannot serve as a lookup key.
    #[error("agent_type is not a usable route key: {reason}")]
    InvalidKey {
        /// Which property the key failed.
        reason: &'static str,
    },
    /// An `upstream_env_names` element is not a variable NAME.
    #[error("{column} element {position} is not an environment variable name")]
    InvalidEnvName {
        /// The screened column.
        column: &'static str,
        /// The offending element's index. The element itself is never carried.
        position: usize,
    },
    /// The declared `effort` is blank or holds whitespace.
    #[error("effort is not a usable level: {reason}")]
    InvalidEffort {
        /// Which property the level failed.
        reason: &'static str,
    },
    /// The route names a harness profile that is not declared. The column is a
    /// live foreign key, so without this the driver's constraint failure would
    /// reach the caller as an untyped server fault for what is caller input.
    #[error("route names harness profile {profile_name:?}, which is not declared")]
    UnknownProfile {
        /// The referent the route named.
        profile_name: String,
    },
    /// No `settings.db` is wired, or it refused the operation.
    #[error(transparent)]
    Settings(#[from] crate::tools::settings::SettingsModelToolError),
}

/// Intercepts the route-specific refusals so they stay branchable at the
/// wire rather than collapsing into the generic settings arm.
impl From<hylla_settings::SettingsError> for AdminRouteToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        match err {
            hylla_settings::SettingsError::InvalidRouteKey { reason } => {
                Self::InvalidKey { reason }
            }
            hylla_settings::SettingsError::InvalidRouteEnvName {
                column, position, ..
            } => Self::InvalidEnvName { column, position },
            hylla_settings::SettingsError::InvalidRouteEffort { reason } => {
                Self::InvalidEffort { reason }
            }
            other => Self::Settings(other.into()),
        }
    }
}

impl From<AdminRouteToolError> for rmcp::ErrorData {
    fn from(err: AdminRouteToolError) -> Self {
        let message = err.to_string();
        match err {
            AdminRouteToolError::InvalidKey { reason } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-route-key",
                    "reason": reason,
                })),
            ),
            AdminRouteToolError::InvalidEnvName { column, position } => {
                rmcp::ErrorData::invalid_params(
                    message,
                    Some(serde_json::json!({
                        "hylla_error": "invalid-route-env-name",
                        "column": column,
                        "position": position,
                    })),
                )
            }
            AdminRouteToolError::InvalidEffort { reason } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-route-effort",
                    "reason": reason,
                })),
            ),
            AdminRouteToolError::UnknownProfile { profile_name } => {
                rmcp::ErrorData::invalid_params(
                    message,
                    Some(serde_json::json!({
                        "hylla_error": "unknown-harness-profile",
                        "profile_name": profile_name,
                    })),
                )
            }
            AdminRouteToolError::Settings(inner) => inner.into(),
        }
    }
}

/// Caller-supplied agent route, locally mirrored for JSON Schema.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
#[schemars(transform = require_deny_set_ref)]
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
    /// Upstream argv tail, stored exactly as declared. Required, as every
    /// declared column below: the write replaces the row, so a default would
    /// silently strip what is stored.
    pub upstream_args: Vec<String>,
    /// Environment variable names required upstream, never their values.
    pub upstream_env_names: Vec<String>,
    /// Reference to the builtin-tool deny-set asset. Required key, nullable
    /// value: `null` is no declaration, `""` names the empty-named asset
    /// (DL-304), and an omitted key is refused rather than read as either.
    #[serde(deserialize_with = "Option::deserialize")]
    pub deny_set_ref: Option<String>,
    /// Reasoning effort the harness is launched at, in its own vocabulary (`low`, `high`, …).
    /// Required key, nullable value: `null` declares none and the harness runs its default.
    #[serde(deserialize_with = "Option::deserialize")]
    pub effort: Option<String>,
}

/// Lists `deny_set_ref` and `effort` as required while keeping their nullable type:
/// `#[schemars(required)]` would advertise a bare string and hide `null`, the
/// explicit no-declaration the parser accepts.
fn require_deny_set_ref(schema: &mut schemars::Schema) {
    let nullable_required = ["deny_set_ref", "effort"].map(serde_json::Value::from);
    if let Some(serde_json::Value::Array(required)) = schema.get_mut("required") {
        required.extend(nullable_required);
    } else {
        schema.insert(
            "required".to_owned(),
            serde_json::Value::Array(nullable_required.to_vec()),
        );
    }
}

impl AgentRouteDeclarationWire {
    /// Lowers the wire declaration onto the stored row.
    ///
    /// `updated_at` is a placeholder: the repo owns the clock and re-stamps on
    /// every write, so a caller cannot backdate a declaration through here.
    fn lower(self) -> AgentRouteRow {
        AgentRouteRow {
            agent_type: self.agent_type,
            kind: self.kind,
            profile_name: self.profile_name,
            model: self.model,
            base_policy_ref: self.base_policy_ref,
            upstream_command: self.upstream_command,
            upstream_args: self.upstream_args,
            upstream_env_names: self.upstream_env_names,
            updated_at: OffsetDateTime::UNIX_EPOCH,
            deny_set_ref: self.deny_set_ref,
            effort: self.effort,
        }
    }
}

/// One stored agent route, as persisted.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentRouteOutput {
    /// Declaration key resolved at spawn.
    pub agent_type: String,
    /// Harness-kind label, verbatim.
    pub kind: String,
    /// Harness profile this route spawns through.
    pub profile_name: String,
    /// Model id handed to the harness.
    pub model: String,
    /// Reference to the sealed base-policy asset.
    pub base_policy_ref: String,
    /// Upstream executable.
    pub upstream_command: String,
    /// Upstream argv tail, exactly as declared.
    pub upstream_args: Vec<String>,
    /// Environment variable NAMES, never their values.
    pub upstream_env_names: Vec<String>,
    /// Reference to the builtin-tool deny-set asset; absent stays distinct from
    /// the empty-named asset.
    pub deny_set_ref: Option<String>,
    /// Declared reasoning effort; absent means the harness default.
    pub effort: Option<String>,
}

impl From<AgentRouteRow> for AgentRouteOutput {
    fn from(row: AgentRouteRow) -> Self {
        Self {
            agent_type: row.agent_type,
            kind: row.kind,
            profile_name: row.profile_name,
            model: row.model,
            base_policy_ref: row.base_policy_ref,
            upstream_command: row.upstream_command,
            upstream_args: row.upstream_args,
            upstream_env_names: row.upstream_env_names,
            deny_set_ref: row.deny_set_ref,
            effort: row.effort,
        }
    }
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

/// The exact key a write landed on.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminRoutesSetOutput {
    /// Route key the write resolved to.
    pub agent_type: String,
}

/// The stored routes, with truncation REPORTED rather than silent.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminRoutesListOutput {
    /// Stored routes, ascending by `agent_type`.
    pub routes: Vec<AgentRouteOutput>,
    /// Whether an explicit `limit` cut the listing short.
    pub truncated: bool,
}

impl HyllaServer {
    /// Sets the route, naming an undeclared referent rather than letting the
    /// foreign key surface as an untyped driver fault.
    ///
    /// The probe does not REPLACE the constraint and is not claimed to: a
    /// profile retired between the probe and the write still fails the key, in
    /// the transaction, where integrity belongs. It converts the ordinary case —
    /// a caller naming a profile that was never declared — from a server fault
    /// into a refusal that says which name missed.
    async fn run_admin_routes_set(
        &self,
        params: AdminRoutesSetParams,
    ) -> Result<AdminRoutesSetOutput, AdminRouteToolError> {
        let route = params.route.lower();
        let agent_type = route.agent_type.clone();
        let db = self.settings_db()?;
        if db.harness_get(&route.profile_name).await?.is_none() {
            return Err(AdminRouteToolError::UnknownProfile {
                profile_name: route.profile_name,
            });
        }
        db.routes_set(&route).await?;
        Ok(AdminRoutesSetOutput { agent_type })
    }

    async fn run_admin_routes_list(
        &self,
        params: AdminRoutesListParams,
    ) -> Result<AdminRoutesListOutput, AdminRouteToolError> {
        let limit = params.limit.map(|n| n as usize);
        let listing = self.settings_db()?.routes_list(limit).await?;
        Ok(AdminRoutesListOutput {
            routes: listing.items.into_iter().map(Into::into).collect(),
            truncated: listing.truncated,
        })
    }
}

#[tool_router(router = admin_routes_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Declares or replaces one agent route.
    #[tool(
        name = "hylla_admin_routes_set",
        description = "Orch-only: validates and sets one caller-supplied agent route. \
                       upstream_env_names holds variable NAMES; a pasted value is refused."
    )]
    async fn hylla_admin_routes_set_tool(
        &self,
        Parameters(params): Parameters<AdminRoutesSetParams>,
    ) -> Result<Json<AdminRoutesSetOutput>, rmcp::ErrorData> {
        self.run_admin_routes_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists stored routes, reporting any truncation an explicit limit made.
    #[tool(
        name = "hylla_admin_routes_list",
        description = "Orch-only: lists agent routes with explicit truncation only."
    )]
    async fn hylla_admin_routes_list_tool(
        &self,
        Parameters(params): Parameters<AdminRoutesListParams>,
    ) -> Result<Json<AdminRoutesListOutput>, rmcp::ErrorData> {
        self.run_admin_routes_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DECLARED: [&str; 4] = [
        "upstream_args",
        "upstream_env_names",
        "deny_set_ref",
        "effort",
    ];

    fn declaration() -> serde_json::Value {
        serde_json::json!({
            "agent_type": "enricher",
            "kind": "claude-code",
            "profile_name": "claude",
            "model": "opus",
            "base_policy_ref": "packaging/lagom/researcher.toml",
            "upstream_command": "claude",
            "upstream_args": ["-p", "b c"],
            "upstream_env_names": ["SYNTHETIC_TOKEN_NAME"],
            "deny_set_ref": "packaging/lagom/deny/researcher.toml",
            "effort": "low",
        })
    }

    /// The set replaces the row, so an omitted declared column read as "none"
    /// would silently strip what is stored.
    #[test]
    fn omitting_a_declared_column_is_refused_naming_it() {
        serde_json::from_value::<AgentRouteDeclarationWire>(declaration()).expect("control");
        for field in DECLARED {
            let mut value = declaration();
            value
                .as_object_mut()
                .expect("object")
                .remove(field)
                .unwrap_or_else(|| panic!("declares {field}"));
            let err = serde_json::from_value::<AgentRouteDeclarationWire>(value)
                .expect_err("an omitted declared column must refuse");
            assert!(
                err.to_string()
                    .contains(&format!("missing field `{field}`")),
                "{err}"
            );
        }
    }

    /// `null` is the explicit no-declaration; a named asset reaches the row.
    #[test]
    fn deny_set_ref_null_and_named_both_lower_verbatim() {
        let named = serde_json::from_value::<AgentRouteDeclarationWire>(declaration())
            .expect("named")
            .lower();
        assert_eq!(
            named.deny_set_ref.as_deref(),
            Some("packaging/lagom/deny/researcher.toml")
        );
        assert_eq!(named.upstream_args, vec!["-p".to_owned(), "b c".to_owned()]);
        assert_eq!(named.effort.as_deref(), Some("low"));

        let mut value = declaration();
        value["deny_set_ref"] = serde_json::Value::Null;
        value["effort"] = serde_json::Value::Null;
        let absent = serde_json::from_value::<AgentRouteDeclarationWire>(value)
            .expect("null is a declaration")
            .lower();
        assert_eq!(absent.deny_set_ref, None);
        assert_eq!(absent.effort, None);
    }

    /// A blank or whitespace effort refused by the store reaches the wire as invalid params,
    /// branchable by its own tag.
    #[tokio::test]
    async fn a_blank_effort_is_an_invalid_params_refusal() {
        let db = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("open");
        db.seed_default_harness_profiles().await.expect("seed");
        for bad in ["", "lo w"] {
            let mut value = declaration();
            value["effort"] = serde_json::Value::from(bad);
            let route = serde_json::from_value::<AgentRouteDeclarationWire>(value)
                .expect("parses")
                .lower();
            let err = db.routes_set(&route).await.expect_err("must refuse");
            let wire = rmcp::ErrorData::from(AdminRouteToolError::from(err));
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS, "{bad:?}");
            assert_eq!(
                wire.data.as_ref().and_then(|d| d.get("hylla_error")),
                Some(&serde_json::json!("invalid-route-effort")),
                "{bad:?}: {wire:?}"
            );
        }
    }

    /// The advertised schema must agree with the parser, or a caller reading
    /// it omits a column and is refused for following the contract.
    #[test]
    fn schema_lists_every_declared_column_as_required() {
        let schema =
            serde_json::to_value(schemars::schema_for!(AgentRouteDeclarationWire)).expect("json");
        let required = schema["required"].as_array().expect("required list");
        for field in DECLARED {
            assert!(
                required.iter().any(|r| r == field),
                "{field} not required: {schema}"
            );
        }
        for nullable in ["deny_set_ref", "effort"] {
            assert_eq!(
                schema["properties"][nullable]["type"],
                serde_json::json!(["string", "null"]),
                "null must stay advertised as the explicit no-declaration: {schema}"
            );
        }
    }
}
