//! `hylla_admin_agent_type_{upsert,get,list,delete,start_line}` — orchestrator MCP
//! surface for the types of agent a user defines, over the `settings.db` agent-type
//! rows, and the start line a type's start profile fills, shown word by word.
//!
//! Orch-only authority is enforced once at the shared
//! [`rmcp::ServerHandler::call_tool`] dispatch boundary, not in these handlers.
//! Every rule a type must follow is the storage leaf's; this surface lowers the
//! wire shape, makes one call, and carries the refusal out by its own tag.

use hylla_settings::launcher_arguments::Values;
use hylla_settings::{
    AgentTypeFreshOrKept, AgentTypeKey, AgentTypeRow, AgentTypeStartLineError, AgentTypeWrite,
    LineSource, LineWord, StartRowsError, WhenCutOff,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Why an admin agent-type call failed, as the caller must branch on it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum AdminAgentTypeToolError {
    /// The name is blank, or has leading or trailing whitespace.
    #[error("agent type name is not usable: {reason}")]
    InvalidName {
        /// Which half of the rule the name broke.
        reason: &'static str,
    },
    /// The lagom limit names a ceiling nothing declares.
    #[error("agent type lagom_limit names ceiling {name:?}, which is not declared")]
    UnknownLagomLimit {
        /// The ceiling name that resolved to nothing.
        name: String,
    },
    /// Another agent type already has the name.
    #[error("an agent type named {name:?} already exists")]
    NameTaken {
        /// The name the write asked for.
        name: String,
    },
    /// No agent type has the id.
    #[error("no agent type has id {id:?}")]
    UnknownId {
        /// The id the call named.
        id: String,
    },
    /// An update left out a field it must give.
    #[error("an agent type update must give {field}")]
    FieldRequired {
        /// The field the update left out.
        field: &'static str,
    },
    /// The model is not one word a start line can carry. The model is left
    /// out: it is caller content.
    #[error("agent type model is not usable: it {reason}")]
    InvalidModel {
        /// Which part of the rule the model broke.
        reason: &'static str,
    },
    /// No agent type has the name.
    #[error("no agent type is named {name:?}")]
    UnknownName {
        /// The name the call named.
        name: String,
    },
    /// The type names no start profile, so no launcher starts it.
    #[error("agent type {name:?} names no start profile, so it has no start line")]
    NoStartProfile {
        /// The type's name.
        name: String,
    },
    /// The type's start profile needs a model, and neither the values nor the
    /// type give one.
    #[error("agent type {name:?} has no model; set it with hylla_admin_agent_type_upsert")]
    NoModel {
        /// The type's name.
        name: String,
    },
    /// The start profile is not stored, cannot make a start line, or the values
    /// do not fill it, in the store's own words.
    #[error(transparent)]
    StartLine(#[from] StartRowsError),
    /// A get named neither an id nor a name, or both.
    #[error("give exactly one of id or name")]
    InvalidKey,
    /// The `when_cut_off` token is not `bring_back` or `offer`. The value is
    /// left out: it is caller content.
    #[error("agent type when_cut_off must be bring_back or offer")]
    InvalidWhenCutOff,
    /// The `fresh_or_kept` token is not `fresh`, `kept` or `follow_board`. The
    /// value is left out: it is caller content.
    #[error("agent type fresh_or_kept must be fresh, kept or follow_board")]
    InvalidFreshOrKept,
    /// The naming rule does not parse. The rule is left out: the reason names
    /// at most a short slot of plain characters.
    #[error("agent type {field} is not usable: {reason}")]
    InvalidNamingRule {
        /// The field the rule was given for.
        field: &'static str,
        /// Why the rule does not parse.
        reason: hylla_settings::NamingRuleError,
    },
    /// No `settings.db` is wired, or it refused the operation.
    #[error(transparent)]
    Settings(#[from] crate::tools::settings::SettingsModelToolError),
}

/// Intercepts the agent-type refusals so they stay branchable at the wire
/// rather than collapsing into the generic settings arm.
impl From<hylla_settings::SettingsError> for AdminAgentTypeToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        match err {
            hylla_settings::SettingsError::InvalidAgentTypeName { reason } => {
                Self::InvalidName { reason }
            }
            hylla_settings::SettingsError::UnknownLagomAsset { name, .. } => {
                Self::UnknownLagomLimit { name }
            }
            hylla_settings::SettingsError::AgentTypeNameTaken { name } => Self::NameTaken { name },
            hylla_settings::SettingsError::AgentTypeNotFound { id } => Self::UnknownId { id },
            hylla_settings::SettingsError::AgentTypeFieldRequired { field } => {
                Self::FieldRequired { field }
            }
            hylla_settings::SettingsError::InvalidAgentTypeModel { reason } => {
                Self::InvalidModel { reason }
            }
            hylla_settings::SettingsError::InvalidNamingRule { field, reason } => {
                Self::InvalidNamingRule { field, reason }
            }
            other => Self::Settings(other.into()),
        }
    }
}

/// Carries the store's refusal of an agent type's start line onto the tags
/// this surface already gives.
impl From<AgentTypeStartLineError> for AdminAgentTypeToolError {
    fn from(err: AgentTypeStartLineError) -> Self {
        match err {
            AgentTypeStartLineError::UnknownId { id } => Self::UnknownId { id },
            AgentTypeStartLineError::UnknownName { name } => Self::UnknownName { name },
            AgentTypeStartLineError::NoStartProfile { name } => Self::NoStartProfile { name },
            AgentTypeStartLineError::NoModel { name } => Self::NoModel { name },
            AgentTypeStartLineError::Line(inner) => Self::StartLine(*inner),
        }
    }
}

impl From<AdminAgentTypeToolError> for rmcp::ErrorData {
    fn from(err: AdminAgentTypeToolError) -> Self {
        let message = err.to_string();
        match err {
            AdminAgentTypeToolError::InvalidName { reason } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-agent-type-name",
                    "reason": reason,
                })),
            ),
            AdminAgentTypeToolError::UnknownLagomLimit { name } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "unknown-lagom-limit",
                    "name": name,
                })),
            ),
            AdminAgentTypeToolError::NameTaken { name } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "agent-type-name-taken",
                    "name": name,
                })),
            ),
            AdminAgentTypeToolError::UnknownId { id } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "unknown-agent-type",
                    "id": id,
                })),
            ),
            AdminAgentTypeToolError::FieldRequired { field } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "agent-type-field-required",
                    "field": field,
                })),
            ),
            AdminAgentTypeToolError::InvalidModel { reason } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-agent-type-model",
                    "field": "model",
                    "reason": reason,
                })),
            ),
            AdminAgentTypeToolError::UnknownName { name } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "unknown-agent-type",
                    "name": name,
                })),
            ),
            AdminAgentTypeToolError::NoStartProfile { name } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "agent-type-has-no-start-profile",
                    "name": name,
                })),
            ),
            AdminAgentTypeToolError::NoModel { name } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "agent-type-has-no-model",
                    "name": name,
                })),
            ),
            AdminAgentTypeToolError::StartLine(inner) => start_line_error(message, inner),
            AdminAgentTypeToolError::InvalidKey => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({ "hylla_error": "invalid-agent-type-key" })),
            ),
            AdminAgentTypeToolError::InvalidWhenCutOff => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-agent-type-when-cut-off",
                    "field": "when_cut_off",
                })),
            ),
            AdminAgentTypeToolError::InvalidFreshOrKept => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-agent-type-fresh-or-kept",
                    "field": "fresh_or_kept",
                })),
            ),
            AdminAgentTypeToolError::InvalidNamingRule { field, .. } => {
                rmcp::ErrorData::invalid_params(
                    message,
                    Some(serde_json::json!({
                        "hylla_error": "invalid-agent-type-naming-rule",
                        "field": field,
                    })),
                )
            }
            AdminAgentTypeToolError::Settings(inner) => inner.into(),
        }
    }
}

/// Carries a start line refusal out by its own tag, naming the profile it is
/// about. A storage failure takes the settings arm, as every other call does.
fn start_line_error(message: String, err: StartRowsError) -> rmcp::ErrorData {
    let (tag, profile) = match err {
        StartRowsError::ProfileNotFound { name } => ("unknown-start-profile", Some(name)),
        StartRowsError::Unfilled { profile, .. } => ("start-line-unfilled", Some(profile)),
        StartRowsError::Profile { profile, .. } => ("start-profile-cannot-start", Some(profile)),
        StartRowsError::StoredKeyLikeName { .. } => ("start-profile-cannot-start", None),
        StartRowsError::Storage(inner) => {
            return crate::tools::settings::SettingsModelToolError::from(inner).into();
        }
        _ => return rmcp::ErrorData::internal_error(message, None),
    };
    let mut data = serde_json::json!({ "hylla_error": tag });
    if let Some(profile) = profile {
        data["profile"] = serde_json::json!(profile.as_str());
    }
    rmcp::ErrorData::invalid_params(message, Some(data))
}

/// Caller-supplied agent type. Every field but `when_cut_off`,
/// `fresh_or_kept` and `model` is required: the write replaces the
/// declaration, so a default would silently clear what is stored. A create may
/// leave any of the three out and gets the settings default; an update that
/// leaves one out is refused by the store.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentTypeDeclarationWire {
    /// The name a person finds the type by: unique, not blank, not padded.
    pub name: String,
    /// Constitution names, in order.
    pub constitutions: Vec<String>,
    /// The name of a declared lagom ceiling, such as `builder`.
    pub lagom_limit: String,
    /// The name of a start profile, or empty for a type no launcher starts. A
    /// name no start profile has is refused.
    pub profile: String,
    /// First-prompt part names, in order.
    pub prompt_parts: Vec<String>,
    /// Skill names.
    pub skills: Vec<String>,
    /// How an agent of this type is named: a template with the slots `{type}`
    /// and `{n}`, such as `builder-{n}`. A rule that does not parse is refused.
    pub naming_rule: String,
    /// The rule for the start folder and what is copied into it, stored as written.
    pub start_folder_rule: String,
    /// The rule for the working folder, stored as written.
    pub working_folder_rule: String,
    /// What Hylla does with an agent of this type whose session was cut off:
    /// `bring_back` or `offer`. Left out on create means `bring_back`; an
    /// update must give it.
    #[serde(default)]
    pub when_cut_off: Option<String>,
    /// What Hylla does with an agent of this type once its work is done:
    /// `fresh`, `kept` or `follow_board`, which takes the board's switch. Left
    /// out on create means `follow_board`; an update must give it.
    #[serde(default)]
    pub fresh_or_kept: Option<String>,
    /// The model an agent of this type runs on, such as `claude-fable-5-2`: it
    /// fills the `{model}` slot of the type's start line. Empty names none. A
    /// model that starts with a sign, holds anything but ASCII letters, digits
    /// and `._:/@[]-`, or is over 128 bytes is refused. Left out on create
    /// means empty; an update must give it.
    #[serde(default)]
    pub model: Option<String>,
}

impl AgentTypeDeclarationWire {
    /// Lowers the wire declaration onto the write. A left-out `when_cut_off`,
    /// `fresh_or_kept` or `model` stays left out: the store decides what that
    /// means.
    fn lower(self) -> Result<AgentTypeWrite, AdminAgentTypeToolError> {
        let when_cut_off = self
            .when_cut_off
            .map(|raw| WhenCutOff::declared(&raw).ok_or(AdminAgentTypeToolError::InvalidWhenCutOff))
            .transpose()?;
        let fresh_or_kept = self
            .fresh_or_kept
            .map(|raw| {
                AgentTypeFreshOrKept::declared(&raw)
                    .ok_or(AdminAgentTypeToolError::InvalidFreshOrKept)
            })
            .transpose()?;
        Ok(AgentTypeWrite {
            name: self.name,
            constitutions: self.constitutions,
            lagom_limit: self.lagom_limit,
            profile: self.profile,
            prompt_parts: self.prompt_parts,
            skills: self.skills,
            naming_rule: self.naming_rule,
            start_folder_rule: self.start_folder_rule,
            working_folder_rule: self.working_folder_rule,
            when_cut_off,
            fresh_or_kept,
            model: self.model,
        })
    }
}

/// One stored agent type.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AgentTypeOutput {
    /// The id Hylla made at create. It never changes.
    pub id: String,
    /// The name a person finds the type by.
    pub name: String,
    /// Constitution names, in order.
    pub constitutions: Vec<String>,
    /// The name of the lagom ceiling.
    pub lagom_limit: String,
    /// The name of the start profile, or empty for a type no launcher starts.
    pub profile: String,
    /// First-prompt part names, in order.
    pub prompt_parts: Vec<String>,
    /// Skill names.
    pub skills: Vec<String>,
    /// How an agent of this type is named.
    pub naming_rule: String,
    /// The rule for the start folder and what is copied into it.
    pub start_folder_rule: String,
    /// The rule for the working folder.
    pub working_folder_rule: String,
    /// What Hylla does with an agent of this type whose session was cut off:
    /// `bring_back` or `offer`.
    pub when_cut_off: String,
    /// What Hylla does with an agent of this type once its work is done:
    /// `fresh`, `kept` or `follow_board`.
    pub fresh_or_kept: String,
    /// The model an agent of this type runs on, or empty for none.
    pub model: String,
}

impl From<AgentTypeRow> for AgentTypeOutput {
    fn from(row: AgentTypeRow) -> Self {
        let d = row.declaration;
        Self {
            id: row.id,
            name: d.name,
            constitutions: d.constitutions,
            lagom_limit: d.lagom_limit,
            profile: d.profile,
            prompt_parts: d.prompt_parts,
            skills: d.skills,
            naming_rule: d.naming_rule,
            start_folder_rule: d.start_folder_rule,
            working_folder_rule: d.working_folder_rule,
            when_cut_off: d.when_cut_off.as_str().to_owned(),
            fresh_or_kept: d.fresh_or_kept.as_str().to_owned(),
            model: d.model,
        }
    }
}

/// Creates a type when `id` is absent; replaces the type `id` names otherwise.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminAgentTypeUpsertParams {
    /// The id of the type to replace; omitted creates a new type.
    #[serde(default)]
    pub id: Option<String>,
    /// The complete declaration.
    pub agent_type: AgentTypeDeclarationWire,
}

/// Selects one type by exactly one of its id or its name.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminAgentTypeGetParams {
    /// The type's id.
    #[serde(default)]
    pub id: Option<String>,
    /// The type's name.
    #[serde(default)]
    pub name: Option<String>,
}

/// Requests a listing; omission means fully drained.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminAgentTypeListParams {
    /// Explicit truncation limit; omitted means every type.
    pub limit: Option<u32>,
}

/// Selects one type for deletion.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminAgentTypeDeleteParams {
    /// The id of the type to delete.
    pub id: String,
}

/// Example values for the slots a start profile's words name. Each is optional:
/// a place whose slot has no value is left out when it is optional, and the
/// fill refuses it when it is required. A value may be private text, such as
/// the first prompt, so `Debug` shows only which values are given and their
/// sizes.
#[derive(Default, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct StartLineValuesWire {
    /// `{name}`: the agent's name.
    #[serde(default)]
    pub name: Option<String>,
    /// `{id}`: the agent's id.
    #[serde(default)]
    pub id: Option<String>,
    /// `{type}`: unused here; the store fills it with the name of the type read.
    #[serde(default, rename = "type")]
    pub agent_type: Option<String>,
    /// `{type_id}`: unused here; the store fills it with the id of the type read.
    #[serde(default)]
    pub type_id: Option<String>,
    /// `{start_folder}`: the folder the agent starts in.
    #[serde(default)]
    pub start_folder: Option<String>,
    /// `{working_folder}`: the folder the agent works in.
    #[serde(default)]
    pub working_folder: Option<String>,
    /// `{model}`: the model the agent runs on.
    #[serde(default)]
    pub model: Option<String>,
    /// `{settings_file}`: the agent's settings file.
    #[serde(default)]
    pub settings_file: Option<String>,
    /// `{board_config}`: the agent's board connection file.
    #[serde(default)]
    pub board_config: Option<String>,
    /// `{prompt}`: the first prompt.
    #[serde(default)]
    pub prompt: Option<String>,
}

impl StartLineValuesWire {
    /// The values as the fill takes them.
    fn values(&self) -> Values<'_> {
        Values {
            name: self.name.as_deref(),
            id: self.id.as_deref(),
            agent_type: self.agent_type.as_deref(),
            type_id: self.type_id.as_deref(),
            start_folder: self.start_folder.as_deref(),
            working_folder: self.working_folder.as_deref(),
            model: self.model.as_deref(),
            settings_file: self.settings_file.as_deref(),
            board_config: self.board_config.as_deref(),
            prompt: self.prompt.as_deref(),
        }
    }
}

impl std::fmt::Debug for StartLineValuesWire {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let size = |v: &Option<String>| v.as_ref().map(String::len);
        f.debug_struct("StartLineValuesWire")
            .field("name", &size(&self.name))
            .field("id", &size(&self.id))
            .field("type", &size(&self.agent_type))
            .field("type_id", &size(&self.type_id))
            .field("start_folder", &size(&self.start_folder))
            .field("working_folder", &size(&self.working_folder))
            .field("model", &size(&self.model))
            .field("settings_file", &size(&self.settings_file))
            .field("board_config", &size(&self.board_config))
            .field("prompt", &size(&self.prompt))
            .finish()
    }
}

/// Selects one type by exactly one of its id or its name, and the example
/// values its start profile is filled with.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminAgentTypeStartLineParams {
    /// The type's id.
    #[serde(default)]
    pub id: Option<String>,
    /// The type's name.
    #[serde(default)]
    pub name: Option<String>,
    /// The example values; left out means none.
    #[serde(default)]
    pub values: StartLineValuesWire,
}

/// One word of a filled start line and the saved row it came from.
#[derive(Serialize, JsonSchema)]
pub struct StartLineWordOutput {
    /// `before` for the start profile's text before the program, or else the
    /// name of the saved start component whose words made this word.
    pub source: String,
    /// The word exactly as it goes on the line; the text before the program
    /// is shell text, shown as written.
    pub text: String,
}

impl From<LineWord> for StartLineWordOutput {
    fn from(word: LineWord) -> Self {
        let source = match word.source {
            LineSource::Before => "before".to_owned(),
            LineSource::Component(component) => component.as_str().to_owned(),
        };
        Self {
            source,
            text: word.text,
        }
    }
}

/// Shows the source and the size, never the text: a word may hold a value
/// such as the first prompt.
impl std::fmt::Debug for StartLineWordOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartLineWordOutput")
            .field("source", &self.source)
            .field("text", &format_args!("<{} bytes>", self.text.len()))
            .finish()
    }
}

/// The start line one type's start profile makes with the values given.
#[derive(Serialize, JsonSchema)]
pub struct AdminAgentTypeStartLineOutput {
    /// The type's id.
    pub id: String,
    /// The type's name.
    pub agent_type: String,
    /// The start profile the type names.
    pub profile: String,
    /// Every word of the line, in order, each with the row it came from.
    pub words: Vec<StartLineWordOutput>,
    /// The words joined by single spaces, for reading only. It is NOT quoted
    /// shell text: a word that holds a space reads as two here.
    pub line: String,
}

/// Shows the words' sources and sizes, never the line's text.
impl std::fmt::Debug for AdminAgentTypeStartLineOutput {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AdminAgentTypeStartLineOutput")
            .field("id", &self.id)
            .field("agent_type", &self.agent_type)
            .field("profile", &self.profile)
            .field("words", &self.words)
            .field("line", &format_args!("<{} bytes>", self.line.len()))
            .finish()
    }
}

/// The type as the write left it.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminAgentTypeUpsertOutput {
    /// The stored type, with its id.
    pub agent_type: AgentTypeOutput,
}

/// The type a get found, if any.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminAgentTypeGetOutput {
    /// The stored type; absent when none matches.
    pub agent_type: Option<AgentTypeOutput>,
}

/// The stored types, with truncation REPORTED rather than silent.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminAgentTypeListOutput {
    /// Stored types, ascending by name.
    pub agent_types: Vec<AgentTypeOutput>,
    /// Whether an explicit `limit` cut the listing short.
    pub truncated: bool,
}

/// Outcome of a delete, distinguishing a removed row from an absent one.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminAgentTypeDeleteOutput {
    /// The id the delete targeted.
    pub id: String,
    /// Whether a row was actually removed.
    pub deleted: bool,
}

impl HyllaServer {
    async fn run_admin_agent_type_upsert(
        &self,
        params: AdminAgentTypeUpsertParams,
    ) -> Result<AdminAgentTypeUpsertOutput, AdminAgentTypeToolError> {
        let declaration = params.agent_type.lower()?;
        let row = self
            .settings_db()?
            .agent_type_upsert(params.id.as_deref(), &declaration)
            .await?;
        Ok(AdminAgentTypeUpsertOutput {
            agent_type: row.into(),
        })
    }

    async fn run_admin_agent_type_get(
        &self,
        params: AdminAgentTypeGetParams,
    ) -> Result<AdminAgentTypeGetOutput, AdminAgentTypeToolError> {
        let db = self.settings_db()?;
        let row = match (params.id, params.name) {
            (Some(id), None) => db.agent_type_get(&id).await?,
            (None, Some(name)) => db.agent_type_get_by_name(&name).await?,
            _ => return Err(AdminAgentTypeToolError::InvalidKey),
        };
        Ok(AdminAgentTypeGetOutput {
            agent_type: row.map(Into::into),
        })
    }

    async fn run_admin_agent_type_list(
        &self,
        params: AdminAgentTypeListParams,
    ) -> Result<AdminAgentTypeListOutput, AdminAgentTypeToolError> {
        let limit = params.limit.map(|n| n as usize);
        let listing = self.settings_db()?.agent_type_list(limit).await?;
        Ok(AdminAgentTypeListOutput {
            agent_types: listing.items.into_iter().map(Into::into).collect(),
            truncated: listing.truncated,
        })
    }

    async fn run_admin_agent_type_delete(
        &self,
        params: AdminAgentTypeDeleteParams,
    ) -> Result<AdminAgentTypeDeleteOutput, AdminAgentTypeToolError> {
        let deleted = self.settings_db()?.agent_type_delete(&params.id).await?;
        Ok(AdminAgentTypeDeleteOutput {
            id: params.id,
            deleted,
        })
    }

    /// Reads the line the type's start profile makes; every rule of the fill
    /// and every refusal is the store's.
    async fn run_admin_agent_type_start_line(
        &self,
        params: AdminAgentTypeStartLineParams,
    ) -> Result<AdminAgentTypeStartLineOutput, AdminAgentTypeToolError> {
        let db = self.settings_db()?;
        let key = match (params.id.as_deref(), params.name.as_deref()) {
            (Some(id), None) => AgentTypeKey::Id(id),
            (None, Some(name)) => AgentTypeKey::Name(name),
            _ => return Err(AdminAgentTypeToolError::InvalidKey),
        };
        let shown = db
            .agent_type_start_line(key, &params.values.values())
            .await?;
        let (row, words) = (shown.agent_type, shown.words);
        let line = words
            .iter()
            .map(|word| word.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        Ok(AdminAgentTypeStartLineOutput {
            id: row.id,
            agent_type: row.declaration.name,
            profile: row.declaration.profile,
            words: words.into_iter().map(Into::into).collect(),
            line,
        })
    }
}

#[tool_router(router = admin_agent_types_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Creates or replaces one agent type.
    #[tool(
        name = "hylla_admin_agent_type_upsert",
        description = "Orch-only: creates one agent type, or replaces the one its id names. \
                       lagom_limit must name a declared lagom ceiling. \
                       when_cut_off is bring_back or offer; left out on create means \
                       bring_back, and an update must give it. \
                       fresh_or_kept is fresh, kept or follow_board; left out on create \
                       means follow_board, and an update must give it. \
                       model is the model an agent of the type runs on, such as \
                       claude-fable-5-2, and fills --model on its start line; empty names \
                       none, a claude-code type needs one to start, and a model that starts \
                       with a sign, holds anything but ASCII letters, digits and ._:/@[]-, or is \
                       over 128 bytes is refused. Left out on create means \
                       empty, and an update must give it."
    )]
    async fn hylla_admin_agent_type_upsert_tool(
        &self,
        Parameters(params): Parameters<AdminAgentTypeUpsertParams>,
    ) -> Result<Json<AdminAgentTypeUpsertOutput>, rmcp::ErrorData> {
        self.run_admin_agent_type_upsert(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Fetches one agent type by id or by name.
    #[tool(
        name = "hylla_admin_agent_type_get",
        description = "Orch-only: fetches one agent type by its id or by its name."
    )]
    async fn hylla_admin_agent_type_get_tool(
        &self,
        Parameters(params): Parameters<AdminAgentTypeGetParams>,
    ) -> Result<Json<AdminAgentTypeGetOutput>, rmcp::ErrorData> {
        self.run_admin_agent_type_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists stored agent types, reporting any truncation an explicit limit made.
    #[tool(
        name = "hylla_admin_agent_type_list",
        description = "Orch-only: lists agent types with explicit truncation only."
    )]
    async fn hylla_admin_agent_type_list_tool(
        &self,
        Parameters(params): Parameters<AdminAgentTypeListParams>,
    ) -> Result<Json<AdminAgentTypeListOutput>, rmcp::ErrorData> {
        self.run_admin_agent_type_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Deletes one agent type, reporting whether a row existed.
    #[tool(
        name = "hylla_admin_agent_type_delete",
        description = "Orch-only: deletes one agent type by its id."
    )]
    async fn hylla_admin_agent_type_delete_tool(
        &self,
        Parameters(params): Parameters<AdminAgentTypeDeleteParams>,
    ) -> Result<Json<AdminAgentTypeDeleteOutput>, rmcp::ErrorData> {
        self.run_admin_agent_type_delete(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Shows the start line one agent type's start profile makes, word by word.
    #[tool(
        name = "hylla_admin_agent_type_start_line",
        description = "Orch-only, reads only: fills the start profile of one agent type, \
                       named by its id or its name, with the example values given, and shows \
                       the start line word by word, each word with the saved component it came \
                       from, or before for the text before the program. line joins the words \
                       by single spaces for reading; it is not quoted shell text. type and \
                       type_id come from the type read; values given for them are ignored. \
                       Starts nothing and writes nothing."
    )]
    async fn hylla_admin_agent_type_start_line_tool(
        &self,
        Parameters(params): Parameters<AdminAgentTypeStartLineParams>,
    ) -> Result<Json<AdminAgentTypeStartLineOutput>, rmcp::ErrorData> {
        self.run_admin_agent_type_start_line(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_settings::{ProfileName, SettingsDb};
    use hylla_storage_sqlite::SqliteStorage;

    use super::*;
    use crate::ScopeBinding;

    async fn orch_server(settings: SettingsDb) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)).with_settings(settings)
    }

    fn wire(name: &str, lagom_limit: &str) -> AgentTypeDeclarationWire {
        serde_json::from_value(serde_json::json!({
            "name": name,
            "constitutions": ["shared", "build-rules"],
            "lagom_limit": lagom_limit,
            "profile": "",
            "prompt_parts": ["role", "card"],
            "skills": ["build", "test"],
            "naming_rule": "builder-{n}",
            "start_folder_rule": "copy the ignored files from main",
            "working_folder_rule": "lanes/wt-{name}",
        }))
        .expect("a complete declaration parses")
    }

    /// [`wire`] with `when_cut_off` set to `token`, and `fresh_or_kept` and
    /// `model` given, so an update states every field.
    fn wire_cut_off(name: &str, token: &str) -> AgentTypeDeclarationWire {
        let mut declared = wire(name, "builder");
        declared.when_cut_off = Some(token.to_owned());
        declared.fresh_or_kept = Some("follow_board".to_owned());
        declared.model = Some(String::new());
        declared
    }

    /// [`wire`] with `fresh_or_kept` set to `token` and `when_cut_off` given.
    fn wire_fresh_or_kept(name: &str, token: &str) -> AgentTypeDeclarationWire {
        let mut declared = wire_cut_off(name, "bring_back");
        declared.fresh_or_kept = Some(token.to_owned());
        declared
    }

    /// A create that leaves out `fresh_or_kept` reads back `follow_board`;
    /// one that sends `kept` reads back `kept` on a get; an update that leaves
    /// it out is refused naming the field and writes nothing; a token that is
    /// none of the three is refused with its own tag.
    #[tokio::test]
    async fn fresh_or_kept_round_trips_and_an_update_must_give_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;
        let mut left_out = wire_cut_off("plain-type", "bring_back");
        left_out.fresh_or_kept = None;
        let plain = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: left_out,
            })
            .await
            .expect("create without fresh_or_kept")
            .agent_type;
        assert_eq!(plain.fresh_or_kept, "follow_board");

        let kept = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire_fresh_or_kept("kept-type", "kept"),
            })
            .await
            .expect("create kept")
            .agent_type;
        let got = server
            .run_admin_agent_type_get(AdminAgentTypeGetParams {
                id: Some(kept.id.clone()),
                name: None,
            })
            .await
            .expect("get")
            .agent_type
            .expect("found");
        assert_eq!(got.fresh_or_kept, "kept");

        let mut update = wire_cut_off("kept-renamed", "bring_back");
        update.fresh_or_kept = None;
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: Some(kept.id.clone()),
                agent_type: update,
            })
            .await
            .expect_err("an update without fresh_or_kept must refuse")
            .into();
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "agent-type-field-required", "{err:?}");
        assert_eq!(data["field"], "fresh_or_kept", "{err:?}");
        let stored = db
            .agent_type_get(&kept.id)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(
            stored.declaration.name, "kept-type",
            "a refused update wrote"
        );
        assert_eq!(stored.declaration.fresh_or_kept, AgentTypeFreshOrKept::Kept);

        let err: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire_fresh_or_kept("odd-type", "warm"),
            })
            .await
            .expect_err("an unknown token must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = err.data.as_ref().expect("data");
        assert_eq!(
            data["hylla_error"], "invalid-agent-type-fresh-or-kept",
            "{err:?}"
        );
        assert_eq!(data["field"], "fresh_or_kept", "{err:?}");
        assert_eq!(
            db.agent_type_get_by_name("odd-type").await.expect("get"),
            None,
            "a refused entry wrote a row"
        );
    }

    /// A create that leaves out `when_cut_off` reads back `bring_back`; one
    /// that sends `offer` reads back `offer`, on the write and on a get.
    #[tokio::test]
    async fn when_cut_off_defaults_to_bring_back_and_offer_is_kept() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;
        let defaulted = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire("default-type", "builder"),
            })
            .await
            .expect("create without when_cut_off")
            .agent_type;
        assert_eq!(defaulted.when_cut_off, "bring_back");

        let offered = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire_cut_off("offer-type", "offer"),
            })
            .await
            .expect("create with offer")
            .agent_type;
        assert_eq!(offered.when_cut_off, "offer");
        let got = server
            .run_admin_agent_type_get(AdminAgentTypeGetParams {
                id: Some(offered.id),
                name: None,
            })
            .await
            .expect("get")
            .agent_type
            .expect("found");
        assert_eq!(got.when_cut_off, "offer");
    }

    /// An update that leaves out `when_cut_off` reaches the wire as invalid
    /// params with its own tag, naming the field, and the stored `offer`
    /// stays. The same update giving `offer` is the control.
    #[tokio::test]
    async fn an_update_that_leaves_out_when_cut_off_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;
        let created = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire_cut_off("offer-type", "offer"),
            })
            .await
            .expect("create with offer")
            .agent_type;

        let err: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: Some(created.id.clone()),
                agent_type: wire("offer-renamed", "builder"),
            })
            .await
            .expect_err("an update without when_cut_off must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "agent-type-field-required", "{err:?}");
        assert_eq!(data["field"], "when_cut_off", "{err:?}");
        let stored = db
            .agent_type_get(&created.id)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(
            stored.declaration.name, "offer-type",
            "a refused update wrote"
        );
        assert_eq!(stored.declaration.when_cut_off, WhenCutOff::Offer);

        let updated = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: Some(created.id),
                agent_type: wire_cut_off("offer-renamed", "offer"),
            })
            .await
            .expect("control: the same update giving the field")
            .agent_type;
        assert_eq!(updated.name, "offer-renamed");
        assert_eq!(updated.when_cut_off, "offer");
    }

    /// A `when_cut_off` token that is neither value is refused with its own
    /// tag and writes nothing.
    #[tokio::test]
    async fn an_unknown_when_cut_off_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire_cut_off("odd-type", "restart"),
            })
            .await
            .expect_err("an unknown token must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = err.data.as_ref().expect("data");
        assert_eq!(
            data["hylla_error"], "invalid-agent-type-when-cut-off",
            "{err:?}"
        );
        assert_eq!(data["field"], "when_cut_off", "{err:?}");
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );
    }

    /// A naming rule that does not parse is refused with its own tag, naming
    /// the field and echoing none of the rule's text, and writes nothing.
    #[tokio::test]
    async fn a_naming_rule_that_does_not_parse_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;
        let mut declared = wire("odd-type", "builder");
        declared.naming_rule = format!("{{type}}-{{{}}}", "x".repeat(40));
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: declared,
            })
            .await
            .expect_err("a rule that does not parse must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = err.data.as_ref().expect("data");
        assert_eq!(
            data["hylla_error"], "invalid-agent-type-naming-rule",
            "{err:?}"
        );
        assert_eq!(data["field"], "naming_rule", "{err:?}");
        assert_eq!(
            data.as_object().map(serde_json::Map::len),
            Some(2),
            "{err:?}"
        );
        assert!(!err.message.contains("xxxx"), "{err:?}");
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );
    }

    /// The four tools round-trip one type through the store: create makes the
    /// id, both gets and the list find it, an update keeps the id, and a
    /// delete leaves nothing to get.
    #[tokio::test]
    async fn the_tools_round_trip_an_agent_type() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;
        let created = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire("builder-type", "builder"),
            })
            .await
            .expect("create")
            .agent_type;
        assert_eq!(created.name, "builder-type");
        assert_eq!(created.prompt_parts, ["role", "card"]);

        let by_id = server
            .run_admin_agent_type_get(AdminAgentTypeGetParams {
                id: Some(created.id.clone()),
                name: None,
            })
            .await
            .expect("get by id")
            .agent_type
            .expect("found by id");
        assert_eq!(by_id.name, "builder-type");
        let by_name = server
            .run_admin_agent_type_get(AdminAgentTypeGetParams {
                id: None,
                name: Some("builder-type".to_owned()),
            })
            .await
            .expect("get by name")
            .agent_type
            .expect("found by name");
        assert_eq!(by_name.id, created.id);

        let listed = server
            .run_admin_agent_type_list(AdminAgentTypeListParams { limit: None })
            .await
            .expect("list");
        assert_eq!(listed.agent_types.len(), 1);
        assert!(!listed.truncated);

        let renamed = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: Some(created.id.clone()),
                agent_type: wire_cut_off("builder-renamed", "bring_back"),
            })
            .await
            .expect("update")
            .agent_type;
        assert_eq!(renamed.id, created.id, "a rename keeps the id");
        assert_eq!(renamed.name, "builder-renamed");

        let deleted = server
            .run_admin_agent_type_delete(AdminAgentTypeDeleteParams {
                id: created.id.clone(),
            })
            .await
            .expect("delete");
        assert!(deleted.deleted);
        let gone = server
            .run_admin_agent_type_get(AdminAgentTypeGetParams {
                id: Some(created.id),
                name: None,
            })
            .await
            .expect("get after delete");
        assert!(gone.agent_type.is_none());
    }

    /// A model sent on a create reads back on the write and on a get; a create
    /// that leaves it out reads back empty; a model that starts with a dash is
    /// refused with its own tag, naming the field and not the model, and writes
    /// nothing.
    ///
    /// Red: in `AgentTypeDeclarationWire::lower`, change `model: self.model,` to
    /// `model: None,`.
    #[tokio::test]
    async fn the_model_round_trips_on_the_upsert_and_the_get() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;
        let mut declared = wire("model-type", "builder");
        declared.model = Some("claude-opus-5-5".to_owned());
        let created = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: declared,
            })
            .await
            .expect("create with a model")
            .agent_type;
        assert_eq!(created.model, "claude-opus-5-5");
        let got = server
            .run_admin_agent_type_get(AdminAgentTypeGetParams {
                id: Some(created.id),
                name: None,
            })
            .await
            .expect("get")
            .agent_type
            .expect("found");
        assert_eq!(got.model, "claude-opus-5-5");

        let plain = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire("plain-type", "builder"),
            })
            .await
            .expect("create without a model")
            .agent_type;
        assert_eq!(plain.model, "");

        let mut dashed = wire("dashed-type", "builder");
        dashed.model = Some("--model".to_owned());
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: dashed,
            })
            .await
            .expect_err("a model that starts with a dash must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "invalid-agent-type-model", "{err:?}");
        assert_eq!(data["field"], "model", "{err:?}");
        assert!(!err.message.contains("--model"), "{err:?}");
        assert_eq!(
            db.agent_type_get_by_name("dashed-type").await.expect("get"),
            None,
            "a refused entry wrote a row"
        );
    }

    /// An update that leaves out `model` reaches the wire as invalid params
    /// with its own tag, naming the field, and the stored model stays. The same
    /// update giving the model is the control.
    ///
    /// Red: in `AgentTypeWrite::declaration`, change
    /// `model: given(w.model, update, "model")?,` to `model: w.model.unwrap_or_default(),`.
    #[tokio::test]
    async fn an_update_that_leaves_out_model_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;
        let mut declared = wire_cut_off("model-type", "bring_back");
        declared.model = Some("claude-fable-5-2".to_owned());
        let created = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: declared,
            })
            .await
            .expect("create with a model")
            .agent_type;

        let mut update = wire_cut_off("model-renamed", "bring_back");
        update.model = None;
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: Some(created.id.clone()),
                agent_type: update,
            })
            .await
            .expect_err("an update without model must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "agent-type-field-required", "{err:?}");
        assert_eq!(data["field"], "model", "{err:?}");
        let stored = db
            .agent_type_get(&created.id)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(
            stored.declaration.name, "model-type",
            "a refused update wrote"
        );
        assert_eq!(stored.declaration.model, "claude-fable-5-2");

        let mut update = wire_cut_off("model-renamed", "bring_back");
        update.model = Some("claude-opus-5-5".to_owned());
        let updated = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: Some(created.id),
                agent_type: update,
            })
            .await
            .expect("control: the same update giving the model")
            .agent_type;
        assert_eq!(updated.model, "claude-opus-5-5");
    }

    /// An undeclared lagom limit reaches the wire as invalid params carrying
    /// its own tag and the name, and writes nothing. A taken name carries its
    /// own tag too.
    #[tokio::test]
    async fn an_unknown_lagom_limit_and_a_taken_name_carry_their_codes() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let server = orch_server(db.clone()).await;

        let wire_err: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire("researcher-type", "no-such-ceiling"),
            })
            .await
            .expect_err("an undeclared ceiling must refuse")
            .into();
        assert_eq!(wire_err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = wire_err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "unknown-lagom-limit", "{wire_err:?}");
        assert_eq!(data["name"], "no-such-ceiling", "{wire_err:?}");
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );

        server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire("researcher-type", "builder"),
            })
            .await
            .expect("control: a shipped ceiling is declared");
        let taken: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: wire("researcher-type", "builder"),
            })
            .await
            .expect_err("a taken name must refuse")
            .into();
        assert_eq!(taken.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = taken.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "agent-type-name-taken", "{taken:?}");
        assert_eq!(data["name"], "researcher-type", "{taken:?}");
    }

    /// A profile that names no start profile reaches the wire as invalid
    /// params tagged as the caller's own declaration, and writes nothing. The
    /// control: on a store holding the shipped start rows, `claude-code` is
    /// saved and read back as sent.
    #[tokio::test]
    async fn an_unknown_start_profile_is_refused_and_a_known_one_round_trips() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_start_rows()
            .await
            .expect("seed the start rows");
        let server = orch_server(db.clone()).await;
        let mut declared = wire("profile-type", "builder");
        declared.profile = "no-such-profile".to_owned();
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: declared,
            })
            .await
            .expect_err("an unknown start profile must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "invalid-declaration", "{err:?}");
        assert!(err.message.contains("no-such-profile"), "{err:?}");
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );

        let mut declared = wire("profile-type", "builder");
        declared.profile = "claude-code".to_owned();
        let created = server
            .run_admin_agent_type_upsert(AdminAgentTypeUpsertParams {
                id: None,
                agent_type: declared,
            })
            .await
            .expect("control: a shipped start profile exists")
            .agent_type;
        assert_eq!(created.profile, "claude-code");
        let got = server
            .run_admin_agent_type_get(AdminAgentTypeGetParams {
                id: Some(created.id),
                name: None,
            })
            .await
            .expect("get")
            .agent_type
            .expect("found");
        assert_eq!(got.profile, "claude-code");
    }

    /// The text before the program in the shipped claude-code start profile.
    const CLAUDE_BEFORE: &str = "CLAUDE_CONFIG_DIR=$HOME/.claude-hylla \
        CLAUDE_CODE_EXPERIMENTAL_CODE_MODE=1 CLAUDE_CODE_AUTO_COMPACT_WINDOW=733000";
    /// The developer's example: fable9, a builder, with a neutral board path.
    const FABLE9_BOARD: &str = "/s/fable9.mcp.json";
    const FIRST_PROMPT: &str = "Read your newest hand-off card.";
    /// The line a person types to start fable9, each word with the component
    /// that puts it there.
    const FABLE9_LINE: [(&str, &str); 15] = [
        ("before", CLAUDE_BEFORE),
        ("claude-program", "claude"),
        ("claude-board-connection", "--mcp-config"),
        ("claude-board-connection", FABLE9_BOARD),
        ("claude-channels", "--dangerously-load-development-channels"),
        ("claude-channels", "server:hylla_board"),
        ("claude-name", "--name"),
        ("claude-name", "fable9"),
        ("claude-model", "--model"),
        ("claude-model", "claude-fable-5-2"),
        ("claude-permission-mode", "--permission-mode"),
        ("claude-permission-mode", "auto"),
        ("claude-agent-type", "--append-system-prompt"),
        ("claude-agent-type", "Your Hylla agent type is builder."),
        ("claude-first-prompt", FIRST_PROMPT),
    ];
    const START_LINE_TOOL: &str = "hylla_admin_agent_type_start_line";

    /// A server over a store holding the shipped start rows and agent types.
    async fn shipped_server() -> (SettingsDb, HyllaServer) {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_start_rows()
            .await
            .expect("seed the start rows");
        db.seed_default_agent_types()
            .await
            .expect("seed the agent types");
        let server = orch_server(db.clone()).await;
        (db, server)
    }

    fn fable9_values() -> StartLineValuesWire {
        serde_json::from_value(serde_json::json!({
            "name": "fable9",
            "type": "builder",
            "model": "claude-fable-5-2",
            "board_config": FABLE9_BOARD,
            "prompt": FIRST_PROMPT,
        }))
        .expect("the example values parse")
    }

    fn by_name(name: &str, values: StartLineValuesWire) -> AdminAgentTypeStartLineParams {
        AdminAgentTypeStartLineParams {
            id: None,
            name: Some(name.to_owned()),
            values,
        }
    }

    fn traced(shown: &AdminAgentTypeStartLineOutput) -> Vec<(&str, &str)> {
        shown
            .words
            .iter()
            .map(|word| (word.source.as_str(), word.text.as_str()))
            .collect()
    }

    /// The shipped builder type with the fable9 example shows every word of
    /// the line a person types, in order, each with its component, and `line`
    /// joins them by single spaces; `Debug` of the values and of the answer
    /// shows neither the first prompt nor the board path. The same call with no
    /// model shows the same line with the shipped builder's own model,
    /// `claude-opus-5-5`, in the `claude-model` place.
    #[tokio::test]
    async fn the_builder_type_shows_the_fable9_line_word_by_word() {
        let (_db, server) = shipped_server().await;
        let shown = server
            .run_admin_agent_type_start_line(by_name("builder", fable9_values()))
            .await
            .expect("the builder type fills");
        assert_eq!(traced(&shown), FABLE9_LINE);
        let joined = FABLE9_LINE
            .iter()
            .map(|(_, text)| *text)
            .collect::<Vec<_>>()
            .join(" ");
        assert_eq!(shown.line, joined);
        assert_eq!(shown.agent_type, "builder");
        assert_eq!(shown.profile, "claude-code");
        for shown_debug in [format!("{:?}", fable9_values()), format!("{shown:?}")] {
            assert!(!shown_debug.contains(FIRST_PROMPT), "{shown_debug}");
            assert!(!shown_debug.contains(FABLE9_BOARD), "{shown_debug}");
        }

        let mut no_model = fable9_values();
        no_model.model = None;
        let shown = server
            .run_admin_agent_type_start_line(by_name("builder", no_model))
            .await
            .expect("the type's own model fills the place");
        let own: Vec<_> = FABLE9_LINE
            .iter()
            .map(|&(source, text)| match (source, text) {
                ("claude-model", "claude-fable-5-2") => (source, "claude-opus-5-5"),
                word => word,
            })
            .collect();
        assert_ne!(own, FABLE9_LINE, "the example line names another model");
        assert_eq!(traced(&shown), own);
    }

    /// A type whose start profile needs a model, with no model of its own and
    /// none given, is refused in plain words that name it and the fix, with its
    /// own tag. Control: the same call with a model given fills.
    ///
    /// Red: in `From<AgentTypeStartLineError> for AdminAgentTypeToolError`, change
    /// `AgentTypeStartLineError::NoModel { name } => Self::NoModel { name },` to
    /// `AgentTypeStartLineError::NoModel { name } => Self::NoStartProfile { name },`.
    #[tokio::test]
    async fn a_claude_type_with_no_model_is_refused_with_its_own_tag() {
        let (db, server) = shipped_server().await;
        let mut bare = db
            .agent_type_get_by_name("builder")
            .await
            .expect("get")
            .expect("the builder type is shipped")
            .declaration;
        bare.name = "bare-builder".to_owned();
        bare.model = String::new();
        db.agent_type_upsert(None, &bare.stated())
            .await
            .expect("a type with no model");
        let mut no_model = fable9_values();
        no_model.model = None;
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_start_line(by_name("bare-builder", no_model))
            .await
            .expect_err("a claude-code type with no model has no line")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            err.message,
            "agent type \"bare-builder\" has no model; set it with hylla_admin_agent_type_upsert"
        );
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "agent-type-has-no-model", "{err:?}");
        assert_eq!(data["name"], "bare-builder", "{err:?}");

        server
            .run_admin_agent_type_start_line(by_name("bare-builder", fable9_values()))
            .await
            .expect("control: a model given fills");
    }

    /// A type that names no start profile is refused in plain words that
    /// name it, with its own tag. Control: the builder type, asked the same
    /// way, fills.
    #[tokio::test]
    async fn a_type_with_no_start_profile_is_refused_in_plain_words() {
        let (db, server) = shipped_server().await;
        let mut no_line = db
            .agent_type_get_by_name("builder")
            .await
            .expect("read")
            .expect("the shipped builder")
            .declaration;
        no_line.name = "no-line".to_owned();
        no_line.profile = String::new();
        no_line.model = String::new();
        db.agent_type_upsert(None, &no_line.stated())
            .await
            .expect("a type that names no start profile");
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_start_line(by_name("no-line", fable9_values()))
            .await
            .expect_err("a type with no start profile has no line")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            err.message,
            "agent type \"no-line\" names no start profile, so it has no start line"
        );
        let data = err.data.as_ref().expect("data");
        assert_eq!(
            data["hylla_error"], "agent-type-has-no-start-profile",
            "{err:?}"
        );
        assert_eq!(data["name"], "no-line", "{err:?}");

        server
            .run_admin_agent_type_start_line(by_name("builder", fable9_values()))
            .await
            .expect("control: the builder type fills");
    }

    /// A name and an id no type has are each refused as an unknown agent type,
    /// naming what was asked for. Control: the builder type's own id fills.
    #[tokio::test]
    async fn an_unknown_type_is_refused_and_a_known_id_fills() {
        let (db, server) = shipped_server().await;
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_start_line(by_name("no-such-type", fable9_values()))
            .await
            .expect_err("an unknown name must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(err.message, "no agent type is named \"no-such-type\"");
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "unknown-agent-type", "{err:?}");
        assert_eq!(data["name"], "no-such-type", "{err:?}");

        let err: rmcp::ErrorData = server
            .run_admin_agent_type_start_line(AdminAgentTypeStartLineParams {
                id: Some("no-such-id".to_owned()),
                name: None,
                values: fable9_values(),
            })
            .await
            .expect_err("an unknown id must refuse")
            .into();
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "unknown-agent-type", "{err:?}");
        assert_eq!(data["id"], "no-such-id", "{err:?}");

        let builder = db
            .agent_type_get_by_name("builder")
            .await
            .expect("get")
            .expect("the builder type is shipped");
        let shown = server
            .run_admin_agent_type_start_line(AdminAgentTypeStartLineParams {
                id: Some(builder.id.clone()),
                name: None,
                values: fable9_values(),
            })
            .await
            .expect("control: the builder type's id fills");
        assert_eq!(shown.id, builder.id);
        assert_eq!(traced(&shown), FABLE9_LINE);
    }

    /// Values that do not fill the profile are refused in the store's own
    /// words, tagged and naming the profile. Control: the same type with the
    /// example values fills.
    #[tokio::test]
    async fn values_that_do_not_fill_are_refused_in_the_stores_words() {
        let (_db, server) = shipped_server().await;
        let err: rmcp::ErrorData = server
            .run_admin_agent_type_start_line(by_name("builder", StartLineValuesWire::default()))
            .await
            .expect_err("a required place with no value must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        let unfilled = "start profile \"claude-code\" cannot be filled: ";
        assert!(err.message.starts_with(unfilled), "{err:?}");
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "start-line-unfilled", "{err:?}");
        assert_eq!(data["profile"], "claude-code", "{err:?}");

        server
            .run_admin_agent_type_start_line(by_name("builder", fable9_values()))
            .await
            .expect("control: the example values fill");
    }

    /// A type whose start profile is no longer stored is refused in the store's
    /// own words, tagged and naming the profile. Control: before the profile
    /// is deleted, the same call fills.
    #[tokio::test]
    async fn a_type_whose_start_profile_is_gone_is_refused_in_the_stores_words() {
        let (db, server) = shipped_server().await;
        server
            .run_admin_agent_type_start_line(by_name("builder", fable9_values()))
            .await
            .expect("control: the builder type fills");
        let profile = ProfileName::parse("claude-code").expect("a profile name");
        assert!(db.start_profile_delete(&profile).await.expect("delete"));

        let err: rmcp::ErrorData = server
            .run_admin_agent_type_start_line(by_name("builder", fable9_values()))
            .await
            .expect_err("a profile that is gone must refuse")
            .into();
        assert_eq!(err.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(err.message, "no start profile named \"claude-code\"");
        let data = err.data.as_ref().expect("data");
        assert_eq!(data["hylla_error"], "unknown-start-profile", "{err:?}");
        assert_eq!(data["profile"], "claude-code", "{err:?}");
    }

    /// The start line tool is advertised and classed as reading, so it never
    /// waits for the person. Control: the upsert of the same family is classed
    /// as writing and waits.
    #[test]
    fn the_start_line_tool_is_advertised_and_reads_only() {
        use crate::tools::settings_request::needs_approval;

        let spec = crate::registry::find(START_LINE_TOOL).expect("registered");
        assert!(!spec.mutating, "{START_LINE_TOOL} is classed as a write");
        assert!(!spec.planned);
        assert_eq!(spec.authority, crate::registry::AuthorityClass::Sm);
        assert!(!needs_approval(START_LINE_TOOL));
        let routed = HyllaServer::combined_tool_router().list_all();
        assert!(
            routed.iter().any(|tool| tool.name == START_LINE_TOOL),
            "{START_LINE_TOOL} is not advertised"
        );
        assert!(needs_approval("hylla_admin_agent_type_upsert"));
    }
}
