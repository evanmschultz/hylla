//! `hylla_admin_artifact_type_{list,get,create,update,delete,default_set}` and
//! `hylla_admin_prompt_set_types_set` — the orchestrator surface over the open
//! artifact-type registry (DL-383 item 3): the types an ingest may declare,
//! which prompt sets serve each, and the user's per-type prompt set.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//! No ingest reads the per-type prompt set: it is what a visible field is
//! pre-filled from, never a default.

use std::num::NonZeroUsize;

use hylla_model::{Splitter, TypeSplit};
use hylla_settings::{ArtifactType, ArtifactTypeError, Description, ProfileName};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Why an artifact-type call failed.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminArtifactTypeToolError {
    /// A name is not a usable [`ProfileName`].
    #[error(transparent)]
    InvalidName(#[from] hylla_settings::ProfileNameError),
    /// A description shows nothing.
    #[error("add a description: say what this type is for")]
    InvalidDescription(#[from] hylla_settings::DescriptionError),
    /// The declared splitter is not one of Hylla's.
    #[error(transparent)]
    UnknownSplitter(#[from] hylla_model::UnknownSplitter),
    /// The registry refused the call.
    #[error(transparent)]
    Registry(#[from] ArtifactTypeError),
    /// No `settings.db` is wired.
    #[error(transparent)]
    Settings(#[from] crate::tools::settings::SettingsModelToolError),
}

impl From<hylla_settings::SettingsError> for AdminArtifactTypeToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        Self::Settings(err.into())
    }
}

impl From<AdminArtifactTypeToolError> for rmcp::ErrorData {
    fn from(err: AdminArtifactTypeToolError) -> Self {
        let err = match err {
            AdminArtifactTypeToolError::Settings(inner) => return inner.into(),
            other => other,
        };
        let message = err.to_string();
        // What was refused, by name, so a caller can tell which key missed.
        let name = match &err {
            AdminArtifactTypeToolError::Registry(
                ArtifactTypeError::NotFound { name }
                | ArtifactTypeError::AlreadyExists { name }
                | ArtifactTypeError::NoCovers { name }
                | ArtifactTypeError::BadCover { name, .. }
                | ArtifactTypeError::SplitTooLarge { name, .. }
                | ArtifactTypeError::ServedBy { name, .. }
                | ArtifactTypeError::UnknownPromptSet { name },
            ) => name.as_str().to_owned(),
            AdminArtifactTypeToolError::Registry(ArtifactTypeError::UnknownTypes { names }) => {
                names
                    .iter()
                    .map(ProfileName::as_str)
                    .collect::<Vec<_>>()
                    .join(", ")
            }
            AdminArtifactTypeToolError::Registry(ArtifactTypeError::NotServed {
                prompt_group,
                ..
            }) => prompt_group.as_str().to_owned(),
            _ => String::new(),
        };
        let tag = match &err {
            AdminArtifactTypeToolError::InvalidName(_) => "invalid-name",
            AdminArtifactTypeToolError::InvalidDescription(_) => "invalid-description",
            AdminArtifactTypeToolError::UnknownSplitter(_) => "invalid-split",
            AdminArtifactTypeToolError::Registry(inner) => match inner {
                ArtifactTypeError::NotFound { .. } => "artifact-type-not-found",
                ArtifactTypeError::AlreadyExists { .. } => "artifact-type-exists",
                ArtifactTypeError::NoCovers { .. } | ArtifactTypeError::BadCover { .. } => {
                    "invalid-covers"
                }
                ArtifactTypeError::SplitTooLarge { .. } => "invalid-split",
                ArtifactTypeError::ServedBy { .. } => "artifact-type-served",
                ArtifactTypeError::UnknownTypes { .. } => "artifact-type-not-found",
                ArtifactTypeError::UnknownPromptSet { .. } => "prompt-set-not-found",
                ArtifactTypeError::NotServed { .. } => "prompt-set-does-not-serve-type",
                ArtifactTypeError::Settings(_) => {
                    return rmcp::ErrorData::internal_error(message, None);
                }
            },
            AdminArtifactTypeToolError::Settings(_) => unreachable!("returned above"),
        };
        rmcp::ErrorData::invalid_params(
            message,
            Some(serde_json::json!({ "hylla_error": tag, "name": name })),
        )
    }
}

/// Lists every artifact type; takes nothing.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactTypeListParams {}

/// Selects one artifact type.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactTypeNameParams {
    /// The type's name.
    pub name: String,
}

/// Declares or replaces one artifact type.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactTypeWriteParams {
    /// The type's name.
    pub name: String,
    /// What the type is for, in one short plain line.
    pub description: String,
    /// Language and format names it covers: parser languages (`rust`,
    /// `markdown`), document formats (`pdf`), and build files
    /// (`dockerfile`, `github-actions`, `lockfile`).
    pub covers: Vec<String>,
    /// The rule this type's over-size content is cut under: `lines` (last
    /// line break, then whitespace) or `paragraphs` (last blank line first).
    #[schemars(schema_with = "splitter_schema")]
    pub splitter: String,
    /// The size, in characters, this type's content is cut at. An ingest of
    /// the type that splits at another size is refused.
    pub split_max_chars: NonZeroUsize,
}

/// The wire schema of a splitter name: a string naming one of Hylla's rules,
/// listed from [`Splitter::ALL`] so the schema a caller reads and the names
/// this build accepts cannot drift apart. The field stays a string on the wire
/// so a wrong name reaches [`Splitter::parse`] and is refused naming every
/// rule, rather than as a generic deserialize error.
fn splitter_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
    let names: Vec<&str> = Splitter::ALL.into_iter().map(Splitter::name).collect();
    schemars::json_schema!({
        "type": "string",
        "enum": names,
    })
}

/// Declares which artifact types one prompt set serves.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PromptSetTypesParams {
    /// The prompt set (a prompt group).
    pub prompt_set: String,
    /// Every type it serves; empty serves none.
    pub artifact_types: Vec<String>,
}

/// Declares the user's prompt set for one type.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ArtifactTypeDefaultParams {
    /// The type.
    pub artifact_type: String,
    /// The prompt set; omitted clears the choice.
    pub prompt_set: Option<String>,
}

/// One artifact type, as the registry holds it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ArtifactTypeOutput {
    /// The type's name.
    pub name: String,
    /// What it is for.
    pub description: String,
    /// What it covers, sorted.
    pub covers: Vec<String>,
    /// The splitter it declares; absent on a type an earlier release wrote,
    /// which every ingest refuses until one is declared.
    pub splitter: Option<String>,
    /// The size it declares, in characters; absent as `splitter` is.
    pub split_max_chars: Option<usize>,
    /// The user's prompt set for it, if declared.
    pub default_prompt_set: Option<String>,
}

/// Every artifact type.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ArtifactTypeListOutput {
    /// Every type, ascending.
    pub artifact_types: Vec<ArtifactTypeOutput>,
}

/// The outcome of a delete.
#[derive(Debug, Serialize, JsonSchema)]
pub struct ArtifactTypeDeleteOutput {
    /// The type.
    pub name: String,
    /// Whether a row was removed.
    pub deleted: bool,
}

/// The types one prompt set serves after a write.
#[derive(Debug, Serialize, JsonSchema)]
pub struct PromptSetTypesOutput {
    /// The prompt set.
    pub prompt_set: String,
    /// Every type it serves, ascending.
    pub artifact_types: Vec<String>,
}

impl HyllaServer {
    async fn artifact_type_output(
        &self,
        row: ArtifactType,
    ) -> Result<ArtifactTypeOutput, AdminArtifactTypeToolError> {
        let default = self
            .settings_db()?
            .artifact_type_default_prompt(&row.name)
            .await?;
        Ok(ArtifactTypeOutput {
            name: row.name.as_str().to_owned(),
            description: row.description.as_str().to_owned(),
            covers: row.covers,
            splitter: row.split.map(|s| s.splitter.name().to_owned()),
            split_max_chars: row.split.map(|s| s.max_chars.get()),
            default_prompt_set: default.map(|d| d.as_str().to_owned()),
        })
    }

    async fn run_artifact_type_list(
        &self,
    ) -> Result<ArtifactTypeListOutput, AdminArtifactTypeToolError> {
        let rows = self.settings_db()?.artifact_type_list(None).await?.items;
        let mut artifact_types = Vec::with_capacity(rows.len());
        for row in rows {
            artifact_types.push(self.artifact_type_output(row).await?);
        }
        Ok(ArtifactTypeListOutput { artifact_types })
    }

    async fn run_artifact_type_get(
        &self,
        params: ArtifactTypeNameParams,
    ) -> Result<ArtifactTypeOutput, AdminArtifactTypeToolError> {
        let name = ProfileName::parse(&params.name)?;
        let row = self.settings_db()?.artifact_type_get(&name).await?;
        self.artifact_type_output(row).await
    }

    async fn run_artifact_type_write(
        &self,
        params: ArtifactTypeWriteParams,
        create: bool,
    ) -> Result<ArtifactTypeOutput, AdminArtifactTypeToolError> {
        let name = ProfileName::parse(&params.name)?;
        let description = Description::parse(&params.description)?;
        let split = TypeSplit {
            splitter: Splitter::parse(&params.splitter)?,
            max_chars: params.split_max_chars,
        };
        let db = self.settings_db()?;
        let row = if create {
            db.artifact_type_create(&name, &description, &params.covers, split)
                .await?
        } else {
            db.artifact_type_update(&name, &description, &params.covers, split)
                .await?
        };
        self.artifact_type_output(row).await
    }

    async fn run_artifact_type_delete(
        &self,
        params: ArtifactTypeNameParams,
    ) -> Result<ArtifactTypeDeleteOutput, AdminArtifactTypeToolError> {
        let name = ProfileName::parse(&params.name)?;
        let deleted = self.settings_db()?.artifact_type_delete(&name).await?;
        Ok(ArtifactTypeDeleteOutput {
            name: name.as_str().to_owned(),
            deleted,
        })
    }

    async fn run_prompt_set_types_set(
        &self,
        params: PromptSetTypesParams,
    ) -> Result<PromptSetTypesOutput, AdminArtifactTypeToolError> {
        let set = ProfileName::parse(&params.prompt_set)?;
        let types = params
            .artifact_types
            .iter()
            .map(|t| ProfileName::parse(t))
            .collect::<Result<Vec<_>, _>>()?;
        let served = self
            .settings_db()?
            .prompt_group_types_set(&set, &types)
            .await?;
        Ok(PromptSetTypesOutput {
            prompt_set: set.as_str().to_owned(),
            artifact_types: served.iter().map(|t| t.as_str().to_owned()).collect(),
        })
    }

    async fn run_artifact_type_default_set(
        &self,
        params: ArtifactTypeDefaultParams,
    ) -> Result<ArtifactTypeOutput, AdminArtifactTypeToolError> {
        let name = ProfileName::parse(&params.artifact_type)?;
        let db = self.settings_db()?;
        match params.prompt_set {
            Some(set) => {
                db.artifact_type_default_prompt_set(&name, &ProfileName::parse(&set)?)
                    .await?;
            }
            None => {
                db.artifact_type_default_prompt_clear(&name).await?;
            }
        }
        let row = db.artifact_type_get(&name).await?;
        self.artifact_type_output(row).await
    }
}

#[tool_router(router = admin_artifact_types_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Lists every declared artifact type.
    #[tool(
        name = "hylla_admin_artifact_type_list",
        description = "Orch-only: lists every artifact type an ingest may declare, with what each covers and the user's prompt set for it."
    )]
    async fn hylla_admin_artifact_type_list_tool(
        &self,
        Parameters(ArtifactTypeListParams {}): Parameters<ArtifactTypeListParams>,
    ) -> Result<Json<ArtifactTypeListOutput>, rmcp::ErrorData> {
        self.run_artifact_type_list()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Fetches one artifact type.
    #[tool(
        name = "hylla_admin_artifact_type_get",
        description = "Orch-only: fetches one artifact type."
    )]
    async fn hylla_admin_artifact_type_get_tool(
        &self,
        Parameters(params): Parameters<ArtifactTypeNameParams>,
    ) -> Result<Json<ArtifactTypeOutput>, rmcp::ErrorData> {
        self.run_artifact_type_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Declares a new artifact type.
    #[tool(
        name = "hylla_admin_artifact_type_create",
        description = "Orch-only: declares a new artifact type with a description, the languages and formats it covers, and its splitter and split size."
    )]
    async fn hylla_admin_artifact_type_create_tool(
        &self,
        Parameters(params): Parameters<ArtifactTypeWriteParams>,
    ) -> Result<Json<ArtifactTypeOutput>, rmcp::ErrorData> {
        self.run_artifact_type_write(params, true)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Replaces an artifact type's description, covers and split.
    #[tool(
        name = "hylla_admin_artifact_type_update",
        description = "Orch-only: replaces one artifact type's description, what it covers, and its splitter and split size."
    )]
    async fn hylla_admin_artifact_type_update_tool(
        &self,
        Parameters(params): Parameters<ArtifactTypeWriteParams>,
    ) -> Result<Json<ArtifactTypeOutput>, rmcp::ErrorData> {
        self.run_artifact_type_write(params, false)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Deletes an artifact type no prompt set serves.
    #[tool(
        name = "hylla_admin_artifact_type_delete",
        description = "Orch-only: deletes one artifact type when no prompt set serves it."
    )]
    async fn hylla_admin_artifact_type_delete_tool(
        &self,
        Parameters(params): Parameters<ArtifactTypeNameParams>,
    ) -> Result<Json<ArtifactTypeDeleteOutput>, rmcp::ErrorData> {
        self.run_artifact_type_delete(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Declares which types one prompt set serves.
    #[tool(
        name = "hylla_admin_prompt_set_types_set",
        description = "Orch-only: declares which artifact types one prompt set serves, replacing the list."
    )]
    async fn hylla_admin_prompt_set_types_set_tool(
        &self,
        Parameters(params): Parameters<PromptSetTypesParams>,
    ) -> Result<Json<PromptSetTypesOutput>, rmcp::ErrorData> {
        self.run_prompt_set_types_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Declares or clears the user's prompt set for one type.
    #[tool(
        name = "hylla_admin_artifact_type_default_set",
        description = "Orch-only: declares the prompt set the app shows pre-filled for one artifact type, or clears it. No ingest reads it."
    )]
    async fn hylla_admin_artifact_type_default_set_tool(
        &self,
        Parameters(params): Parameters<ArtifactTypeDefaultParams>,
    ) -> Result<Json<ArtifactTypeOutput>, rmcp::ErrorData> {
        self.run_artifact_type_default_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_storage_sqlite::SqliteStorage;

    use super::*;
    use crate::ScopeBinding;

    async fn server() -> HyllaServer {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("storage");
        let settings = hylla_settings::SettingsDb::open_in_memory()
            .await
            .expect("settings");
        settings
            .seed_default_artifact_types()
            .await
            .expect("seed types");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)).with_settings(settings)
    }

    /// The schema a caller reads names every splitter this build accepts, and
    /// no other, with the field's own description kept: a caller building a
    /// call from the schema alone picks a name that is accepted.
    #[test]
    fn the_write_schema_lists_exactly_the_splitters_this_build_accepts() {
        let schema = schemars::schema_for!(ArtifactTypeWriteParams);
        let field = &schema.as_value()["properties"]["splitter"];
        let listed: Vec<&str> = field["enum"]
            .as_array()
            .unwrap_or_else(|| panic!("no enum on splitter: {field}"))
            .iter()
            .map(|v| v.as_str().expect("a name"))
            .collect();
        assert_eq!(
            listed,
            Splitter::ALL.map(Splitter::name),
            "the schema and the parser must name the same rules"
        );
        for name in &listed {
            assert!(
                Splitter::parse(name).is_ok(),
                "{name} is listed but refused"
            );
        }
        assert!(
            field["description"]
                .as_str()
                .is_some_and(|d| d.contains("paragraphs")),
            "the field keeps its description: {field}"
        );
    }

    #[tokio::test]
    async fn the_registry_is_editable_through_the_tools() {
        let s = server().await;
        let names = |out: &ArtifactTypeListOutput| {
            out.artifact_types
                .iter()
                .map(|t| t.name.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            names(&s.run_artifact_type_list().await.expect("list")),
            ["code", "docs", "ebook", "paper"]
        );
        let made = s
            .run_artifact_type_write(
                ArtifactTypeWriteParams {
                    name: "julia".into(),
                    description: "Julia notebooks.".into(),
                    covers: vec!["markdown".into()],
                    splitter: "paragraphs".into(),
                    split_max_chars: NonZeroUsize::new(1500).expect("positive"),
                },
                true,
            )
            .await
            .expect("create");
        assert_eq!(made.covers, ["markdown"]);
        assert_eq!(
            (made.splitter.as_deref(), made.split_max_chars),
            (Some("paragraphs"), Some(1500))
        );
        let unknown = s
            .run_artifact_type_write(
                ArtifactTypeWriteParams {
                    name: "julia".into(),
                    description: "Julia notebooks.".into(),
                    covers: vec!["markdown".into()],
                    splitter: "sentences".into(),
                    split_max_chars: NonZeroUsize::new(1500).expect("positive"),
                },
                false,
            )
            .await
            .expect_err("no such splitter");
        let data = rmcp::ErrorData::from(unknown);
        assert!(data.message.contains("lines"), "{}", data.message);
        assert_eq!(data.data.expect("data")["hylla_error"], "invalid-split");
        s.settings_db()
            .expect("settings")
            .group_create(&ProfileName::parse("jl").unwrap())
            .await
            .expect("group");
        let served = s
            .run_prompt_set_types_set(PromptSetTypesParams {
                prompt_set: "jl".into(),
                artifact_types: vec!["julia".into()],
            })
            .await
            .expect("serve");
        assert_eq!(served.artifact_types, ["julia"]);
        let with_default = s
            .run_artifact_type_default_set(ArtifactTypeDefaultParams {
                artifact_type: "julia".into(),
                prompt_set: Some("jl".into()),
            })
            .await
            .expect("default");
        assert_eq!(with_default.default_prompt_set.as_deref(), Some("jl"));
        let refused = s
            .run_artifact_type_delete(ArtifactTypeNameParams {
                name: "julia".into(),
            })
            .await
            .expect_err("a served type refuses");
        let data = rmcp::ErrorData::from(refused);
        assert_eq!(
            data.data.expect("data")["hylla_error"],
            "artifact-type-served"
        );
    }
}
