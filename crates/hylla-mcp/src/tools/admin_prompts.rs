//! `hylla_admin_prompt_{upsert,get,list,delete}` — orchestrator MCP surface for
//! prompt-template administration over the `settings.db` prompt registry.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//!
//! A read miss is a typed refusal rather than an empty success, because INV-101
//! forbids a fallback body: a caller that read a miss as a blank template would
//! run the wrong prompt instead of stopping.

use hylla_settings::ProfileName;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Why an admin prompt call failed, as the caller must branch on it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminPromptToolError {
    /// No template is declared under the exact key. A typed miss rather than a
    /// blank body, because INV-101 forbids a fallback: a caller that read a miss
    /// as an empty template would run the wrong prompt instead of stopping.
    #[error("no prompt template declared under ({prompt_group}, {node_type}, {action})")]
    NotFound {
        /// Group half of the key the lookup used.
        prompt_group: String,
        /// Node type half of the key the lookup used.
        node_type: String,
        /// Action half of the key the lookup used.
        action: String,
    },
    /// A write named a component that does not exist. Tagged like the group
    /// tools' own miss, so a caller branches on one tag for "no such component".
    #[error("{message}")]
    GroupNotFound {
        /// The component the write named.
        name: String,
        /// The store's own sentence, which says how to fix it.
        message: String,
    },
    /// The caller's group name is not a usable [`ProfileName`].
    #[error(transparent)]
    InvalidGroup(#[from] hylla_settings::ProfileNameError),
    /// No `settings.db` is wired, or it refused the operation.
    #[error(transparent)]
    Settings(#[from] crate::tools::settings::SettingsModelToolError),
    /// The shipped prompt definitions a write is judged against did not parse:
    /// a build defect, never the caller's.
    #[error(transparent)]
    Shipped(#[from] hylla_prompt::ProfileResolveError),
}

impl From<hylla_settings::SettingsError> for AdminPromptToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        match err {
            hylla_settings::SettingsError::UnknownPromptGroup { ref prompt_group } => {
                Self::GroupNotFound {
                    name: prompt_group.as_str().to_owned(),
                    message: err.to_string(),
                }
            }
            other => Self::Settings(other.into()),
        }
    }
}

impl From<AdminPromptToolError> for rmcp::ErrorData {
    fn from(err: AdminPromptToolError) -> Self {
        let message = err.to_string();
        match err {
            AdminPromptToolError::NotFound {
                prompt_group,
                node_type,
                action,
            } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "prompt-not-found",
                    "prompt_group": prompt_group,
                    "node_type": node_type,
                    "action": action,
                })),
            ),
            AdminPromptToolError::GroupNotFound { name, .. } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "group-not-found",
                    "name": name,
                })),
            ),
            AdminPromptToolError::InvalidGroup(_) => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({ "hylla_error": "invalid-prompt-group" })),
            ),
            AdminPromptToolError::Settings(inner) => inner.into(),
            AdminPromptToolError::Shipped(_) => rmcp::ErrorData::internal_error(message, None),
        }
    }
}

/// Declares one prompt template for an explicit key.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminPromptUpsertParams {
    /// The prompt component the body belongs to. Required: no component is
    /// picked for the caller.
    pub prompt_group: String,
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
    /// The prompt component the key is in. Required: no component is picked
    /// for the caller.
    pub prompt_group: String,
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
    /// Explicit truncation limit; omitted means every template.
    pub limit: Option<u32>,
}

/// One row of the listing: the key plus its stored body.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminPromptListRow {
    /// Group the row is filed under.
    pub prompt_group: String,
    /// Node type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
    /// The stored body, unmodified.
    pub template: String,
}

/// The stored templates, with truncation REPORTED rather than silent.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminPromptListOutput {
    /// Stored templates, ascending by group, node type, action.
    pub templates: Vec<AdminPromptListRow>,
    /// Whether an explicit `limit` cut the listing short.
    pub truncated: bool,
}

/// The exact key a write landed on, as normalized.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminPromptKeyOutput {
    /// Group the write landed in.
    pub prompt_group: String,
    /// Node type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
}

/// One stored prompt template, as persisted.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminPromptGetOutput {
    /// Group the lookup resolved to.
    pub prompt_group: String,
    /// Node type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
    /// The stored body, unmodified.
    pub template: String,
}

/// Outcome of a delete, distinguishing a removed row from an absent one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminPromptDeleteOutput {
    /// Group the delete resolved to.
    pub prompt_group: String,
    /// Node type half of the key.
    pub node_type: String,
    /// Action half of the key.
    pub action: String,
    /// Whether a row was actually removed.
    pub deleted: bool,
}

impl HyllaServer {
    async fn run_admin_prompt_list(
        &self,
        params: AdminPromptListParams,
    ) -> Result<AdminPromptListOutput, AdminPromptToolError> {
        // No group means EVERY group: a listing that narrowed to one would
        // report an absence that is really a filter.
        let group = match params.prompt_group {
            Some(raw) => Some(ProfileName::parse(&raw)?),
            None => None,
        };
        let limit = params.limit.map(|n| n as usize);
        let listing = self
            .settings_db()?
            .prompt_list(group.as_ref(), limit)
            .await?;
        Ok(AdminPromptListOutput {
            templates: listing
                .items
                .into_iter()
                .map(|row| AdminPromptListRow {
                    prompt_group: row.prompt_group.as_str().to_string(),
                    node_type: row.node_type,
                    action: row.action,
                    template: row.template,
                })
                .collect(),
            truncated: listing.truncated,
        })
    }

    async fn run_admin_prompt_upsert(
        &self,
        params: AdminPromptUpsertParams,
    ) -> Result<AdminPromptKeyOutput, AdminPromptToolError> {
        let group = ProfileName::parse(&params.prompt_group)?;
        let db = self.settings_db()?;
        db.prompt_upsert(
            hylla_prompt::shipped_components()?,
            &group,
            &params.node_type,
            &params.action,
            &params.template,
        )
        .await?;
        Ok(AdminPromptKeyOutput {
            prompt_group: group.as_str().to_string(),
            node_type: params.node_type,
            action: params.action,
        })
    }

    /// Reads the body verbatim; a miss is the typed refusal INV-101 requires.
    async fn run_admin_prompt_get(
        &self,
        params: AdminPromptKeyParams,
    ) -> Result<AdminPromptGetOutput, AdminPromptToolError> {
        let group = ProfileName::parse(&params.prompt_group)?;
        let db = self.settings_db()?;
        match db
            .prompt_get(&group, &params.node_type, &params.action)
            .await
        {
            Ok(row) => Ok(AdminPromptGetOutput {
                prompt_group: row.prompt_group.as_str().to_string(),
                node_type: row.node_type,
                action: row.action,
                template: row.template,
            }),
            Err(hylla_settings::SettingsError::PromptNotFound {
                prompt_group,
                node_type,
                action,
            }) => Err(AdminPromptToolError::NotFound {
                prompt_group: prompt_group.as_str().to_string(),
                node_type,
                action,
            }),
            Err(other) => Err(other.into()),
        }
    }

    async fn run_admin_prompt_delete(
        &self,
        params: AdminPromptKeyParams,
    ) -> Result<AdminPromptDeleteOutput, AdminPromptToolError> {
        let group = ProfileName::parse(&params.prompt_group)?;
        let db = self.settings_db()?;
        let deleted = db
            .prompt_delete(&group, &params.node_type, &params.action)
            .await?;
        Ok(AdminPromptDeleteOutput {
            prompt_group: group.as_str().to_string(),
            node_type: params.node_type,
            action: params.action,
            deleted,
        })
    }
}

#[tool_router(router = admin_prompts_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Declares or replaces one keyed template.
    #[tool(
        name = "hylla_admin_prompt_upsert",
        description = "Orch-only: declares or replaces one keyed prompt template."
    )]
    async fn hylla_admin_prompt_upsert_tool(
        &self,
        Parameters(params): Parameters<AdminPromptUpsertParams>,
    ) -> Result<Json<AdminPromptKeyOutput>, rmcp::ErrorData> {
        self.run_admin_prompt_upsert(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Returns one stored template; an undeclared key is a typed refusal.
    #[tool(
        name = "hylla_admin_prompt_get",
        description = "Orch-only: fetches one prompt template by group, node type, and action."
    )]
    async fn hylla_admin_prompt_get_tool(
        &self,
        Parameters(params): Parameters<AdminPromptKeyParams>,
    ) -> Result<Json<AdminPromptGetOutput>, rmcp::ErrorData> {
        self.run_admin_prompt_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists stored templates, reporting any truncation an explicit limit made.
    #[tool(
        name = "hylla_admin_prompt_list",
        description = "Orch-only: lists prompt templates, optionally within one declared group, \
                       with explicit truncation only."
    )]
    async fn hylla_admin_prompt_list_tool(
        &self,
        Parameters(params): Parameters<AdminPromptListParams>,
    ) -> Result<Json<AdminPromptListOutput>, rmcp::ErrorData> {
        self.run_admin_prompt_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Removes one keyed template, reporting whether a row existed.
    #[tool(
        name = "hylla_admin_prompt_delete",
        description = "Orch-only: deletes one prompt template by group, node type, and action."
    )]
    async fn hylla_admin_prompt_delete_tool(
        &self,
        Parameters(params): Parameters<AdminPromptKeyParams>,
    ) -> Result<Json<AdminPromptDeleteOutput>, rmcp::ErrorData> {
        self.run_admin_prompt_delete(params)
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

    fn upsert(template: &str) -> AdminPromptUpsertParams {
        AdminPromptUpsertParams {
            prompt_group: "mine".to_owned(),
            node_type: "code.function".to_owned(),
            action: "summarize".to_owned(),
            template: template.to_owned(),
        }
    }

    /// The `default` component's first shipped body coordinate, read off the
    /// shipped definitions rather than restated.
    fn shipped_default_coordinate() -> (String, String) {
        let (components, _) = hylla_workflow::shipped_prompt_seeds().expect("shipped");
        let default = components
            .into_iter()
            .find(|c| c.name.as_str() == "default")
            .expect("a shipped `default` component");
        let body = default.bodies.first().expect("it ships a body");
        (body.node_type.clone(), body.action.clone())
    }

    /// No keyed arm picks a component for the caller: a call without
    /// `prompt_group` is refused where the arguments are read, and the schema
    /// every client reads says it is required. The listing keeps it optional,
    /// because there an absent group means EVERY group, never `default`.
    #[test]
    fn a_keyed_prompt_call_without_a_group_is_refused_and_the_schema_requires_it() {
        let upsert_err = serde_json::from_value::<AdminPromptUpsertParams>(serde_json::json!({
            "node_type": "code.function", "action": "summarize", "template": "summarize it.",
        }))
        .expect_err("an upsert naming no component must refuse");
        assert!(
            upsert_err.to_string().contains("prompt_group"),
            "{upsert_err}"
        );
        let key_err = serde_json::from_value::<AdminPromptKeyParams>(serde_json::json!({
            "node_type": "code.function", "action": "summarize",
        }))
        .expect_err("a get or delete naming no component must refuse");
        assert!(key_err.to_string().contains("prompt_group"), "{key_err}");
        serde_json::from_value::<AdminPromptKeyParams>(serde_json::json!({
            "prompt_group": "mine", "node_type": "code.function", "action": "summarize",
        }))
        .expect("the control: the same call naming a component is read");

        let required = |schema: schemars::Schema| -> Vec<String> {
            schema
                .get("required")
                .and_then(|r| r.as_array())
                .map(|r| {
                    r.iter()
                        .filter_map(|v| v.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        };
        for (arm, schema) in [
            ("upsert", schemars::schema_for!(AdminPromptUpsertParams)),
            ("get/delete", schemars::schema_for!(AdminPromptKeyParams)),
        ] {
            assert!(
                required(schema).contains(&"prompt_group".to_owned()),
                "{arm} must require prompt_group"
            );
        }
        assert!(
            !required(schemars::schema_for!(AdminPromptListParams))
                .contains(&"prompt_group".to_owned()),
            "an absent group on the listing means every group"
        );
    }

    /// A body for a component that does not exist is the caller's to fix, so
    /// it reaches them as `invalid_params` naming the component, and writes
    /// nothing. The shipped `default` has no row on this store yet exists, as
    /// ingest reads it: the same body written there is accepted — which only
    /// holds if the tool passes the shipped definitions to the store.
    #[tokio::test]
    async fn a_body_for_an_absent_component_is_refused_and_a_shipped_one_is_accepted() {
        let db = SettingsDb::open_in_memory()
            .await
            .expect("in-memory settings.db");
        let server = orch_server(db.clone()).await;

        let wire: rmcp::ErrorData = server
            .run_admin_prompt_upsert(AdminPromptUpsertParams {
                prompt_group: "ghost".to_owned(),
                ..upsert("summarize it.")
            })
            .await
            .expect_err("no component named ghost")
            .into();
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "{wire:?}"
        );
        assert!(wire.message.contains("\"ghost\""), "{wire:?}");
        assert_eq!(
            wire.data,
            Some(serde_json::json!({"hylla_error": "group-not-found", "name": "ghost"})),
            "the same tag the group tools give a missing component"
        );

        server
            .run_admin_prompt_upsert(AdminPromptUpsertParams {
                prompt_group: "default".to_owned(),
                ..upsert("summarize it.")
            })
            .await
            .expect("the shipped `default` is a component");
        assert_eq!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .into_iter()
                .map(|row| row.prompt_group.as_str().to_owned())
                .collect::<Vec<_>>(),
            vec!["default".to_owned()],
            "only the accepted write landed"
        );
    }

    /// DL-383 item 2 over the shipped layer, through MCP: a user profile joins
    /// the shipped `default` — never copied into a row here — with the user's
    /// own component. A body the user then writes at a coordinate `default`
    /// ships a body for is refused, naming the profile and both components.
    /// Leaving `default` out of the profile lets the SAME write through.
    #[tokio::test]
    async fn a_body_clashing_with_a_shipped_body_is_refused_over_mcp() {
        use hylla_settings::Description;

        let name = |raw: &str| ProfileName::parse(raw).expect("name");
        let describe = |raw: &str| Description::parse(raw).expect("description");
        let db = SettingsDb::open_in_memory()
            .await
            .expect("in-memory settings.db");
        db.group_create_described(&[], &name("mine"), &describe("my prompts"))
            .await
            .expect("component");
        let shipped = hylla_prompt::shipped_components().expect("shipped");
        db.profile_create(
            shipped,
            &name("p"),
            &describe("p"),
            &[name("mine"), name("default")],
        )
        .await
        .expect("profile over the shipped default");
        let server = orch_server(db.clone()).await;
        let (node_type, action) = shipped_default_coordinate();
        let write = || AdminPromptUpsertParams {
            prompt_group: "mine".to_owned(),
            node_type: node_type.clone(),
            action: action.clone(),
            template: "summarize it.".to_owned(),
        };

        let wire: rmcp::ErrorData = server
            .run_admin_prompt_upsert(write())
            .await
            .expect_err("the shipped default already answers this kind in `p`")
            .into();
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "{wire:?}"
        );
        for part in ["\"p\"", "\"mine\"", "\"default\"", node_type.as_str()] {
            assert!(wire.message.contains(part), "{part:?} missing: {wire:?}");
        }
        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused body still wrote a row"
        );

        db.profile_update(shipped, &name("p"), &describe("p"), &[name("mine")])
            .await
            .expect("leave the shipped default out");
        server
            .run_admin_prompt_upsert(write())
            .await
            .expect("with the clash gone the same write is allowed");
    }

    /// A body the store refuses is the CALLER'S OWN declaration, so it must reach
    /// them as `invalid_params`: `internal_error` says the server broke and sends
    /// an operator to file a bug about the text they just typed.
    ///
    /// BOTH refusal shapes, because [`SettingsError::is_declaration_refusal`]'s
    /// exhaustive match protects the INVENTORY and not the CLASSIFICATION — a
    /// variant moved to the wrong arm compiles, and until now only
    /// `BlankNodeTypeDeclaration` had a guard watching where it landed.
    ///
    /// The control is an unwired server, whose refusal IS the server's and must
    /// stay internal — without it a route answering `invalid_params` to
    /// everything would pass.
    #[tokio::test]
    async fn a_body_the_store_refuses_is_reported_as_the_callers_fault_and_writes_no_row() {
        use hylla_llm::fence::{CLAUSE_MARKER, UNTRUSTED_SLOT};

        let db = SettingsDb::open_in_memory()
            .await
            .expect("in-memory settings.db");
        let server = orch_server(db.clone()).await;

        for body in [
            // BlankPromptTemplate: a WHY with nothing after the clause marker
            // renders to nothing, which stored bytes alone cannot see.
            format!("WHY: for the editor.{CLAUSE_MARKER}  "),
            // UnservablePromptTemplate: a content slot the fence does not enclose.
            format!("summarize this: {UNTRUSTED_SLOT}"),
        ] {
            let wire: rmcp::ErrorData = server
                .run_admin_prompt_upsert(upsert(&body))
                .await
                .expect_err("the store refuses this body")
                .into();
            assert_eq!(
                wire.code,
                rmcp::model::ErrorCode::INVALID_PARAMS,
                "{body:?} was reported as a server fault: {wire:?}"
            );
        }

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let unwired = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let server_fault: rmcp::ErrorData = unwired
            .run_admin_prompt_upsert(upsert("summarize it."))
            .await
            .expect_err("no settings.db is wired")
            .into();
        assert_eq!(
            server_fault.code,
            rmcp::model::ErrorCode::INTERNAL_ERROR,
            "the control must stay a server fault, or the assertions above prove nothing"
        );

        assert!(
            db.prompt_list(None, None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused body still wrote a row"
        );
    }

    /// DL-383 item 2 through the one surface that writes bodies: a body that
    /// would give a stored profile two bodies for one kind is refused as the
    /// caller's to fix, naming the profile, and nothing is written. The control
    /// is the same write into a component no profile joins with the holder.
    #[tokio::test]
    async fn a_body_that_would_give_a_profile_two_bodies_is_refused_over_mcp() {
        use hylla_settings::{Description, ProfileName};

        let name = |raw: &str| ProfileName::parse(raw).expect("name");
        let db = SettingsDb::open_in_memory()
            .await
            .expect("in-memory settings.db");
        for component in ["rust", "docs", "lone"] {
            db.group_create_described(
                &[],
                &name(component),
                &Description::parse(&format!("{component} prompts")).expect("description"),
            )
            .await
            .expect("component");
        }
        db.prompt_upsert(
            &[],
            &name("rust"),
            "code.function",
            "summarize",
            "rust body",
        )
        .await
        .expect("body");
        db.profile_create(
            &[],
            &name("code"),
            &Description::parse("code prompts").expect("description"),
            &[name("rust"), name("docs")],
        )
        .await
        .expect("profile");
        let server = orch_server(db.clone()).await;
        let into = |group: &str| AdminPromptUpsertParams {
            prompt_group: group.to_owned(),
            ..upsert("summarize it.")
        };

        let wire: rmcp::ErrorData = server
            .run_admin_prompt_upsert(into("docs"))
            .await
            .expect_err("a second body for one kind in `code` must refuse")
            .into();
        assert_eq!(
            wire.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "{wire:?}"
        );
        for part in ["\"code\"", "\"rust\"", "\"docs\"", "code.function"] {
            assert!(wire.message.contains(part), "{part:?} missing: {wire:?}");
        }
        assert!(
            db.prompt_get(&name("docs"), "code.function", "summarize")
                .await
                .is_err(),
            "a refused body still wrote a row"
        );

        server
            .run_admin_prompt_upsert(into("lone"))
            .await
            .expect("no profile joins `lone` with the holder");
    }

    /// THE ACCEPT HALF: a body that instructs and fences its slot is written and
    /// reads back byte-identical. Without it the refusals above are satisfied by
    /// a route that refuses everything.
    #[tokio::test]
    async fn a_servable_body_is_written_through_the_tool_and_reads_back_verbatim() {
        let db = SettingsDb::open_in_memory()
            .await
            .expect("in-memory settings.db");
        db.group_create(&ProfileName::parse("mine").expect("name"))
            .await
            .expect("component");
        let server = orch_server(db.clone()).await;
        let body = "summarize it.";

        let key = server
            .run_admin_prompt_upsert(upsert(body))
            .await
            .expect("a servable body is accepted");
        assert_eq!(key.prompt_group, "mine");

        assert_eq!(
            server
                .run_admin_prompt_get(AdminPromptKeyParams {
                    prompt_group: "mine".to_owned(),
                    node_type: "code.function".to_owned(),
                    action: "summarize".to_owned(),
                })
                .await
                .expect("the row reads back")
                .template,
            body
        );
    }
}
