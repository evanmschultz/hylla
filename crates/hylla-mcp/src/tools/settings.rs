//! ORCH-ONLY settings-admin tools:
//! - `hylla_settings_model_{set,get,list}`: per-algo model tiering.
//! - `hylla_settings_provider_{set,get,list}`: provider declarations.
//! - `hylla_settings_direct_route_{set,get}`: global or project-scoped direct routes.
//! - `hylla_settings_enrichment_claim_policy_{set,get}`: claim leases and foreign submits.
//! - `hylla_settings_attachment_limits_{set,get}`: board attachment size limits.
//! - `hylla_settings_board_sync_{set,get}`: open-board refresh rules.
//! - `hylla_settings_board_sessions_{set,get}`: session recipient-picker lifetime.
//! - `hylla_settings_notice_read_sync_{set,get}`: cross-device unread state.
//! - `hylla_settings_board_queue_{set,get}`: board work-queue rules.
//! - `hylla_settings_concept_analogy_policy_get`: concept-link thresholds and budget;
//!   read-only here because writes require approval.
//!
//! All tools use [`crate::registry::AuthorityClass::Sm`]. Unlike WgS writes,
//! which require a bound session identity, Sm reads AND writes refuse a bound
//! authority binding at the shared [`rmcp::ServerHandler::call_tool`] dispatch
//! seam, before wire parameters are deserialized. Only the orchestrator's own
//! UNBOUND serve (no [`crate::authority::AuthorityBinding`]) reaches them;
//! there is no Sm pin a policy could mint. Settings writes still require the
//! person's approval; an unbound caller does not bypass that gate.
//!
//! The three model tools read/mint the `models.<algo_id>` settings.db rows the
//! config cascade later layers ([`hylla_config::AlgoModelSetting`] →
//! `resolve_algo_model`). Their `set` validates through
//! [`hylla_config::AlgoModelSetting::validate`] (which
//! runs `validate_algo_id` + the closed token/positive-cap/non-negative-margin
//! domain rules) BEFORE any `setting_set`, so an invalid setting is a typed,
//! ZERO-partial-write refusal. The wire params carry a local
//! [`ModelSettingDto`](crate::tools::settings::ModelSettingDto) mirror (schema-derived) rather than `AlgoModelSetting`
//! itself, which is not `JsonSchema` — a field added to the config DTO fails
//! THIS build (exhaustive destructure) instead of silently dropping off the wire.

use hylla_config::{AlgoModelSetting, ProviderSetting};
use hylla_settings::{
    DirectRouteBinding, DirectRouteScope, model_setting_key, strip_model_setting_prefix,
    strip_provider_setting_prefix,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;

/// Every settings-model tool fails with one of these — a local type (not the
/// shared [`crate::McpError`]) for the same reason [`crate::tools::audit`]'s
/// error is: each tool module owns its failure surface so a variant added for
/// one tool never widens another's contract. `error.rs` is untouched.
#[derive(Debug, thiserror::Error)]
pub(crate) enum SettingsModelToolError {
    /// No `settings.db` handle is wired on this server. Fail LOUD rather than a
    /// silent no-op: an orch serve that means to admin tiering but forgot to
    /// wire the store is a config error, distinct from an empty-but-present db.
    #[error("settings model tool unavailable: no settings.db configured on this server")]
    SettingsNotConfigured,
    /// `set`'s [`AlgoModelSetting::validate`] rejected the value (bad `algo_id`,
    /// empty model, out-of-domain effort/policy, `cap <= 0`, negative margin).
    /// Raised BEFORE `setting_set`, so the row is never written.
    #[error(transparent)]
    Invalid(#[from] hylla_config::ConfigError),
    /// A `settings.db` driver/reconstruction failure.
    #[error(transparent)]
    Settings(#[from] hylla_settings::SettingsError),
    /// A stored `models.<algo_id>` row deserialized to something that is not a
    /// valid [`AlgoModelSetting`] (externally corrupted / stale-schema blob) —
    /// fail loud on read rather than fabricate a default.
    #[error("stored model setting at `{key}` is not a valid AlgoModelSetting: {source}")]
    Corrupt {
        /// The offending settings key.
        key: String,
        /// The deserialization failure.
        source: serde_json::Error,
    },
    /// A zero lease: every claim would expire as it was taken, so no caller
    /// could ever hold work. Refused before any write.
    #[error("enrichment claim policy refused: lease_ms must be greater than zero")]
    ZeroLease,
    /// A zero size limit would refuse every file. Refused before any write.
    #[error("attachment limits refused: max_bytes must be greater than zero")]
    ZeroMaxBytes,
    /// A zero cadence would ask without pause, and a zero page would hold
    /// nothing. Refused before any write, naming the field.
    #[error("board sync refused: {field} must be greater than zero")]
    ZeroBoardSync {
        /// The zero field.
        field: &'static str,
    },
    /// Redeclaring the queue can change who holds and how a stop reads, so only
    /// the holder's own live serve may ask.
    #[error(
        "`hylla_settings_board_queue_set` refused: only a serve started with --board-channel {holder}, holding that name's lock, asks to change the board's queue"
    )]
    HolderNotBound {
        /// The current name of the declared holder.
        holder: String,
    },
}

impl From<SettingsModelToolError> for rmcp::ErrorData {
    /// Maps each variant onto its wire shape, carrying a stable `hylla_error`
    /// tag for the caller-branchable invalid-setting refusal.
    fn from(err: SettingsModelToolError) -> Self {
        match &err {
            SettingsModelToolError::Invalid(_) => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "invalid-model-setting" })),
            ),
            SettingsModelToolError::ZeroLease => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "invalid-claim-policy" })),
            ),
            SettingsModelToolError::ZeroMaxBytes => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "invalid-attachment-limits" })),
            ),
            SettingsModelToolError::ZeroBoardSync { field } => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": "invalid-board-sync", "field": field })),
            ),
            SettingsModelToolError::HolderNotBound { .. } => rmcp::ErrorData::invalid_params(
                err.to_string(),
                Some(serde_json::json!({ "hylla_error": crate::tools::card::HOLDER_NOT_BOUND })),
            ),
            // A value the CALLER declared, refused before anything was written:
            // theirs to fix, and an internal error would send them to file a bug
            // about their own declaration.
            SettingsModelToolError::Settings(inner) if inner.is_declaration_refusal() => {
                rmcp::ErrorData::invalid_params(
                    err.to_string(),
                    Some(serde_json::json!({ "hylla_error": "invalid-declaration" })),
                )
            }
            SettingsModelToolError::SettingsNotConfigured
            | SettingsModelToolError::Settings(_)
            | SettingsModelToolError::Corrupt { .. } => {
                rmcp::ErrorData::internal_error(err.to_string(), None)
            }
        }
    }
}

/// Wire mirror of [`AlgoModelSetting`] — field-for-field, PRE-validation. Local
/// because `AlgoModelSetting` derives no `JsonSchema`; the [`From`] impls
/// destructure exhaustively so a config-side field addition breaks THIS build
/// instead of silently vanishing from the wire (the [`crate::tools::audit`]
/// drift-guard pattern). `deny_unknown_fields` mirrors [`AlgoModelSetting`]'s
/// own gate: a typo'd/stale wire key (`embeddding_dim`) is a LOUD deserialize
/// error, never silently dropped into a `stored = true` no-op (§1.1.22, S4).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ModelSettingDto {
    /// Provider-prefixed model identifier (required; blank = loud on validate).
    pub model: String,
    /// Raw reasoning-effort token (`low|medium|high|xhigh|max`), or absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
    /// Embedding input-token cap; `<= 0` is a loud validate error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_input_tokens: Option<i64>,
    /// Aggregate per-request token budget; `<= 0` is a loud validate error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_batch_tokens: Option<i64>,
    /// Per-request item cap; `<= 0` is a loud validate error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_batch_items: Option<i64>,
    /// Per-request UTF-8 byte cap; `<= 0` is a loud validate error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_batch_bytes: Option<i64>,
    /// Vector-index dimensionality (embedding algos); `<= 0` is a loud validate
    /// error (fixed width, no `0 = unset`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_dim: Option<i64>,
    /// Send `dimensions = embedding_dim` on the embeddings request. Only
    /// shortening-capable models accept it; `true` needs `embedding_dim`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_dimensions: Option<bool>,
    /// Tokenizer name for the pre-flight guard (embedding algos only).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tokenizer: Option<String>,
    /// Raw over-cap fallback token (`resummarize|split|reject`), or absent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_policy: Option<String>,
    /// Safety margin (tokens); negative is a loud validate error.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub margin: Option<i64>,
}

impl From<ModelSettingDto> for AlgoModelSetting {
    fn from(d: ModelSettingDto) -> Self {
        let ModelSettingDto {
            model,
            reasoning_effort,
            max_input_tokens,
            max_batch_tokens,
            max_batch_items,
            max_batch_bytes,
            embedding_dim,
            request_dimensions,
            tokenizer,
            fallback_policy,
            margin,
        } = d;
        AlgoModelSetting {
            model,
            reasoning_effort,
            max_input_tokens,
            max_batch_tokens,
            max_batch_items,
            max_batch_bytes,
            embedding_dim,
            request_dimensions,
            tokenizer,
            fallback_policy,
            margin,
        }
    }
}

impl From<AlgoModelSetting> for ModelSettingDto {
    fn from(s: AlgoModelSetting) -> Self {
        let AlgoModelSetting {
            model,
            reasoning_effort,
            max_input_tokens,
            max_batch_tokens,
            max_batch_items,
            max_batch_bytes,
            embedding_dim,
            request_dimensions,
            tokenizer,
            fallback_policy,
            margin,
        } = s;
        ModelSettingDto {
            model,
            reasoning_effort,
            max_input_tokens,
            max_batch_tokens,
            max_batch_items,
            max_batch_bytes,
            embedding_dim,
            request_dimensions,
            tokenizer,
            fallback_policy,
            margin,
        }
    }
}

/// Wire params for `hylla_settings_model_set`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SettingsModelSetParams {
    /// Canonical algo id (`[a-z0-9_]`, no `__`/trailing `_`) keying the row.
    pub algo_id: String,
    /// The model setting to validate + persist.
    pub setting: ModelSettingDto,
}

/// Wire params for `hylla_settings_model_get`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SettingsModelGetParams {
    /// The algo id whose setting to fetch.
    pub algo_id: String,
}

/// Wire params for `hylla_settings_model_list`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct SettingsModelListParams {
    /// Explicit row cap. Omitted = every `models.*` row (cursor-drained).
    /// Present = the ONLY truncation source; a cut sets `truncated` (§1.1.22).
    pub limit: Option<u32>,
}

/// `hylla_settings_model_set` output — the persisted algo id (echoed for the
/// caller to confirm the canonical key), always `stored = true` on success.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct SettingsModelSetOutput {
    /// The algo id the row was written under.
    pub algo_id: String,
    /// Always `true` — a returned Ok means the row was upserted.
    pub stored: bool,
}

/// `hylla_settings_model_get` output — the setting, or a typed absent (`found =
/// false`), never a fabricated default.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct SettingsModelGetOutput {
    /// The queried algo id.
    pub algo_id: String,
    /// `true` iff a row existed.
    pub found: bool,
    /// The stored setting when `found`, else `None`.
    pub setting: Option<ModelSettingDto>,
}

/// One `models.<algo_id>` row, wire-shaped.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct ModelSettingEntry {
    /// The algo id (key with the `models.` prefix stripped).
    pub algo_id: String,
    /// The stored setting.
    pub setting: ModelSettingDto,
}

/// `hylla_settings_model_list` output — every `models.*` row plus the explicit
/// truncation flag (never a silent cap).
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct SettingsModelListOutput {
    /// The model rows, key-ordered, honoring any `limit`.
    pub models: Vec<ModelSettingEntry>,
    /// `true` iff an explicit `limit` cut rows that otherwise exist.
    pub truncated: bool,
}

/// Complete provider declaration. Exhaustive conversion prevents a new field
/// disappearing from the MCP surface.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ProviderSettingDto {
    /// OpenAI-compatible HTTP(S) endpoint.
    pub base_url: String,
    /// `none` or `api_key`.
    pub auth_mode: String,
    /// Environment-variable NAME for `api_key`; never a credential value.
    pub key_env_var: Option<String>,
    /// Whole-request timeout in milliseconds, greater than zero.
    pub timeout_ms: i64,
    /// Connection timeout in milliseconds, greater than zero.
    pub connect_timeout_ms: i64,
    /// Optional declared JSON response-format object.
    pub response_format: Option<String>,
    /// Optional declared JSON extra-request object.
    pub request_extra: Option<String>,
}

impl From<ProviderSettingDto> for ProviderSetting {
    fn from(d: ProviderSettingDto) -> Self {
        let ProviderSettingDto {
            base_url,
            auth_mode,
            key_env_var,
            timeout_ms,
            connect_timeout_ms,
            response_format,
            request_extra,
        } = d;
        Self {
            base_url,
            auth_mode,
            key_env_var,
            timeout_ms,
            connect_timeout_ms,
            response_format,
            request_extra,
        }
    }
}

impl From<ProviderSetting> for ProviderSettingDto {
    fn from(s: ProviderSetting) -> Self {
        let ProviderSetting {
            base_url,
            auth_mode,
            key_env_var,
            timeout_ms,
            connect_timeout_ms,
            response_format,
            request_extra,
        } = s;
        Self {
            base_url,
            auth_mode,
            key_env_var,
            timeout_ms,
            connect_timeout_ms,
            response_format,
            request_extra,
        }
    }
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsProviderSetParams {
    /// Canonical provider id.
    pub provider_id: String,
    /// Complete provider declaration.
    pub setting: ProviderSettingDto,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsProviderGetParams {
    /// Canonical provider id.
    pub provider_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsProviderListParams {
    /// Explicit truncation; omitted drains all provider rows.
    pub limit: Option<u32>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct SettingsProviderSetOutput {
    /// Stored provider id.
    pub provider_id: String,
    /// True after the write succeeds.
    pub stored: bool,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct SettingsProviderGetOutput {
    /// Queried provider id.
    pub provider_id: String,
    /// Whether the row exists.
    pub found: bool,
    /// The complete row when present.
    pub setting: Option<ProviderSettingDto>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct ProviderSettingEntry {
    /// Provider id.
    pub provider_id: String,
    /// Complete provider declaration.
    pub setting: ProviderSettingDto,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct SettingsProviderListOutput {
    /// All selected rows.
    pub providers: Vec<ProviderSettingEntry>,
    /// Whether an explicit limit cut the listing.
    pub truncated: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DirectRouteScopeDto {
    /// The fallback declaration for every project.
    Global,
    /// One exact project root.
    Project,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsDirectRouteSetParams {
    /// Task whose model tier is selected.
    pub task: String,
    /// Global or project scope.
    pub scope: DirectRouteScopeDto,
    /// Absolute normalized project root; required for project, refused for global.
    pub project: Option<String>,
    /// Selected model tier; no model is implied.
    pub model_algo_id: String,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsDirectRouteGetParams {
    /// Task whose binding is read.
    pub task: String,
    /// Global or project scope.
    pub scope: DirectRouteScopeDto,
    /// Absolute normalized project root; required for project, refused for global.
    pub project: Option<String>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct SettingsDirectRouteSetOutput {
    /// Stored task.
    pub task: String,
    /// Selected model tier.
    pub model_algo_id: String,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct SettingsDirectRouteGetOutput {
    /// Queried task.
    pub task: String,
    /// Whether a binding exists at this exact scope.
    pub found: bool,
    /// Selected model tier when present.
    pub model_algo_id: Option<String>,
}

fn direct_scope(
    scope: DirectRouteScopeDto,
    project: Option<&str>,
) -> Result<DirectRouteScope<'_>, SettingsModelToolError> {
    match (scope, project) {
        (DirectRouteScopeDto::Global, None) => Ok(DirectRouteScope::Global),
        (DirectRouteScopeDto::Project, Some(project)) => Ok(DirectRouteScope::Project(project)),
        (DirectRouteScopeDto::Global, Some(_)) => {
            Err(hylla_settings::SettingsError::InvalidDirectRouteScope {
                reason: "global scope refuses a project path".to_owned(),
            }
            .into())
        }
        (DirectRouteScopeDto::Project, None) => {
            Err(hylla_settings::SettingsError::InvalidDirectRouteScope {
                reason: "project scope requires a project path".to_owned(),
            }
            .into())
        }
    }
}

/// Wire shape of the enrichment claim policy — the declared lease and whether
/// a caller other than the holder may submit a held node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimPolicyDto {
    /// Lease length in milliseconds; a claim not released within it is
    /// offered again. Must be greater than zero.
    pub lease_ms: u64,
    /// Whether a caller other than the holder may submit a held node.
    pub foreign_submit: bool,
}

/// `hylla_settings_enrichment_claim_policy_get` output — the declared policy,
/// or a typed absent. Absent means every claim refuses until one is declared.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct ClaimPolicyGetOutput {
    /// `true` iff a policy is declared.
    pub found: bool,
    /// The declared policy when `found`.
    pub policy: Option<ClaimPolicyDto>,
}

/// `hylla_settings_enrichment_claim_policy_set` output.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct ClaimPolicySetOutput {
    /// The policy now declared, read back from settings.db.
    pub policy: ClaimPolicyDto,
}

/// Wire params for `hylla_settings_enrichment_claim_policy_get`; it takes none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ClaimPolicyGetParams {}

/// Wire shape of the board attachment size limit.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentLimitsDto {
    /// The largest file, in bytes, a card may attach or read back. Must be
    /// greater than zero.
    pub max_bytes: u64,
}

/// `hylla_settings_attachment_limits_get` output — the declared limit, or a
/// typed absent. Absent means every attach and every read refuses.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct AttachmentLimitsGetOutput {
    /// `true` iff a limit is declared.
    pub found: bool,
    /// The declared limit when `found`.
    pub limits: Option<AttachmentLimitsDto>,
}

/// `hylla_settings_attachment_limits_set` output.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct AttachmentLimitsSetOutput {
    /// The limit now declared, read back from settings.db.
    pub limits: AttachmentLimitsDto,
}

/// Wire params for `hylla_settings_attachment_limits_get`; it takes none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AttachmentLimitsGetParams {}

/// Wire shape of `board.sync`: how an open board view, the desktop's or the
/// phone's, keeps up with the board.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardSyncDto {
    /// How often an open board view asks whether the board moved, and reads
    /// its runs, in milliseconds. Greater than zero.
    pub mark_poll_ms: u64,
    /// The most bytes of cards one page of the Archived lane carries; a page
    /// always holds at least one card. Greater than zero.
    pub archived_page_bytes: u64,
    /// Confirmation wait for a comment send, in milliseconds. Greater than zero.
    pub comment_timeout_ms: u64,
}

/// `hylla_settings_board_sync_get` output: the declaration, or a typed
/// absent. Absent means every board view refuses to keep up.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct BoardSyncGetOutput {
    /// `true` iff `board.sync` is declared.
    pub found: bool,
    /// The declaration when `found`.
    pub sync: Option<BoardSyncDto>,
}

/// `hylla_settings_board_sync_set` output.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct BoardSyncSetOutput {
    /// The declaration now stored, read back from settings.db.
    pub sync: BoardSyncDto,
}

/// Wire params for `hylla_settings_board_sync_get`; it takes none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardSyncGetParams {}

/// Whether opening an item clears its bubbles on every device.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoticeReadSyncDto {
    pub sync: bool,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct NoticeReadSyncGetOutput {
    pub found: bool,
    pub preference: Option<NoticeReadSyncDto>,
}

#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct NoticeReadSyncSetOutput {
    pub preference: NoticeReadSyncDto,
}

#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NoticeReadSyncGetParams {}

fn board_sync_dto(s: hylla_settings::BoardSync) -> BoardSyncDto {
    BoardSyncDto {
        mark_poll_ms: s.mark_poll_ms.get(),
        archived_page_bytes: s.archived_page_bytes.get(),
        comment_timeout_ms: s.comment_timeout_ms.get(),
    }
}

/// Wire shape of how long a session stays in the recipient picker.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardSessionsDto {
    /// Whole days after a session last connected that it stays listed. One
    /// or more.
    pub shown_days: u32,
}

/// `hylla_settings_board_sessions_get` output — the declared window, or a
/// typed absent. Absent means the picker refuses to list sessions.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct BoardSessionsGetOutput {
    /// `true` iff a window is declared.
    pub found: bool,
    /// The declared window when `found`.
    pub sessions: Option<BoardSessionsDto>,
}

/// `hylla_settings_board_sessions_set` output.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct BoardSessionsSetOutput {
    /// The window now declared, read back from settings.db.
    pub sessions: BoardSessionsDto,
}

/// Wire params for `hylla_settings_board_sessions_get`; it takes none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardSessionsGetParams {}

/// The declared meaning of an assignment state, independent of its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueueStateMeansDto {
    /// May be handed out when unblocked.
    Waiting,
    /// Its assignee is working on it.
    Active,
    /// Waits for an action.
    Held,
    /// Releases dependent work.
    Finished,
}

/// One user-named assignment state.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct QueueStateDto {
    /// The declared name.
    pub name: String,
    /// What the state means to the queue.
    pub means: QueueStateMeansDto,
}

/// An event that can hand out the next work.
// A second event system beside workflow events; card refactor-one-core-after-dogfood-2026-11-05.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum QueueTriggerDto {
    /// Work was assigned.
    Assigned,
    /// The agent is free.
    Available,
    /// The agent finished or stopped.
    Finished,
    /// A blocker was released.
    Released,
    /// A session's own serve found work the session is owed.
    OwedCheck,
}

/// The whole editable board queue declaration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardQueueDto {
    /// Every allowed assignment state and its meaning.
    pub states: Vec<QueueStateDto>,
    /// Columns from which work can be handed out.
    pub eligible_columns: Vec<String>,
    /// Columns that release dependent work.
    pub released_columns: Vec<String>,
    /// Whole seconds without a signal before an owner counts as quiet.
    pub quiet_seconds: u32,
    /// Whole seconds between a channel serve's looks for work its session is owed.
    pub owed_check_seconds: u32,
    /// Events that hand out next work.
    pub triggers: Vec<QueueTriggerDto>,
    /// The name used to write handed-over work.
    pub writes_as: String,
    /// The board name who alone sets or lifts a hold and hears an escalation
    /// on a row with no owner.
    pub holds_by: String,
}

impl From<BoardQueueDto> for hylla_settings::BoardQueue {
    fn from(dto: BoardQueueDto) -> Self {
        let BoardQueueDto {
            states,
            eligible_columns,
            released_columns,
            quiet_seconds,
            owed_check_seconds,
            triggers,
            writes_as,
            holds_by,
        } = dto;
        Self {
            states: states
                .into_iter()
                .map(|state| hylla_settings::QueueState {
                    name: state.name,
                    means: match state.means {
                        QueueStateMeansDto::Waiting => hylla_settings::QueueStateMeans::Waiting,
                        QueueStateMeansDto::Active => hylla_settings::QueueStateMeans::Active,
                        QueueStateMeansDto::Held => hylla_settings::QueueStateMeans::Held,
                        QueueStateMeansDto::Finished => hylla_settings::QueueStateMeans::Finished,
                    },
                })
                .collect(),
            eligible_columns,
            released_columns,
            quiet_seconds,
            owed_check_seconds,
            triggers: triggers
                .into_iter()
                // A second event system's mapping; card refactor-one-core-after-dogfood-2026-11-05.
                .map(|trigger| match trigger {
                    QueueTriggerDto::Assigned => hylla_settings::QueueTrigger::Assigned,
                    QueueTriggerDto::Available => hylla_settings::QueueTrigger::Available,
                    QueueTriggerDto::Finished => hylla_settings::QueueTrigger::Finished,
                    QueueTriggerDto::Released => hylla_settings::QueueTrigger::Released,
                    QueueTriggerDto::OwedCheck => hylla_settings::QueueTrigger::OwedCheck,
                })
                .collect(),
            writes_as,
            holds_by,
        }
    }
}

impl From<hylla_settings::BoardQueue> for BoardQueueDto {
    fn from(queue: hylla_settings::BoardQueue) -> Self {
        let hylla_settings::BoardQueue {
            states,
            eligible_columns,
            released_columns,
            quiet_seconds,
            owed_check_seconds,
            triggers,
            writes_as,
            holds_by,
        } = queue;
        Self {
            states: states
                .into_iter()
                .map(|state| QueueStateDto {
                    name: state.name,
                    means: match state.means {
                        hylla_settings::QueueStateMeans::Waiting => QueueStateMeansDto::Waiting,
                        hylla_settings::QueueStateMeans::Active => QueueStateMeansDto::Active,
                        hylla_settings::QueueStateMeans::Held => QueueStateMeansDto::Held,
                        hylla_settings::QueueStateMeans::Finished => QueueStateMeansDto::Finished,
                    },
                })
                .collect(),
            eligible_columns,
            released_columns,
            quiet_seconds,
            owed_check_seconds,
            triggers: triggers
                .into_iter()
                .map(|trigger| match trigger {
                    hylla_settings::QueueTrigger::Assigned => QueueTriggerDto::Assigned,
                    hylla_settings::QueueTrigger::Available => QueueTriggerDto::Available,
                    hylla_settings::QueueTrigger::Finished => QueueTriggerDto::Finished,
                    hylla_settings::QueueTrigger::Released => QueueTriggerDto::Released,
                    hylla_settings::QueueTrigger::OwedCheck => QueueTriggerDto::OwedCheck,
                })
                .collect(),
            writes_as,
            holds_by,
        }
    }
}

/// The declared queue, or an explicit absent result.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct BoardQueueGetOutput {
    /// Whether the queue is declared.
    pub found: bool,
    /// Absent means queue operations refuse until a declaration is stored.
    pub queue: Option<BoardQueueDto>,
}

/// The declaration read back after a successful write.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct BoardQueueSetOutput {
    /// The stored queue.
    pub queue: BoardQueueDto,
}

/// The queue read takes no arguments.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardQueueGetParams {}

/// One model's concept-link thresholds on the wire.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, JsonSchema)]
pub struct ConceptModelThresholdsDto {
    /// Lowest embedding similarity, from 0 to 1, at which a pair goes on to
    /// the judge.
    pub embed: f64,
    /// Lowest judge confidence, from 0 to 1, at which a pair is linked.
    pub judge: f64,
}

/// The declared `concepts.analogy_policy` row on the wire.
#[derive(Debug, Clone, PartialEq, Serialize, JsonSchema)]
pub struct ConceptAnalogyPolicyDto {
    /// Thresholds keyed by the exact model id.
    pub thresholds: std::collections::BTreeMap<String, ConceptModelThresholdsDto>,
    /// Most candidate pairs one link run or submission keeps; a cut is
    /// reported by the run.
    pub budget: u32,
}

/// `hylla_settings_concept_analogy_policy_get` output — the declared row, or
/// a typed absent. Absent means every concept link run refuses.
#[derive(Debug, Serialize, JsonSchema, PartialEq)]
pub struct ConceptAnalogyPolicyGetOutput {
    /// `true` iff the row is declared.
    pub found: bool,
    /// The declared row when `found`.
    pub policy: Option<ConceptAnalogyPolicyDto>,
}

/// Wire params for `hylla_settings_concept_analogy_policy_get`; it takes none.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ConceptAnalogyPolicyGetParams {}

fn concept_analogy_policy_dto(p: hylla_config::ConceptAnalogyPolicy) -> ConceptAnalogyPolicyDto {
    ConceptAnalogyPolicyDto {
        thresholds: p
            .thresholds
            .iter()
            .map(|(model, t)| {
                (
                    model.to_owned(),
                    ConceptModelThresholdsDto {
                        embed: t.embed,
                        judge: t.judge,
                    },
                )
            })
            .collect(),
        budget: p.budget.get(),
    }
}

#[tool_router(router = settings_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Declares the enrichment claim policy (orch-only).
    #[tool(
        name = "hylla_settings_enrichment_claim_policy_set",
        description = "Orch-only: declares the enrichment claim lease (lease_ms > 0) and whether another caller may submit a held node."
    )]
    async fn hylla_settings_enrichment_claim_policy_set_tool(
        &self,
        Parameters(params): Parameters<ClaimPolicyDto>,
    ) -> Result<Json<ClaimPolicySetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_enrichment_claim_policy_set")?;
        self.run_claim_policy_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads the declared enrichment claim policy (orch-only).
    #[tool(
        name = "hylla_settings_enrichment_claim_policy_get",
        description = "Orch-only: reads the declared enrichment claim policy; absent means claims refuse."
    )]
    async fn hylla_settings_enrichment_claim_policy_get_tool(
        &self,
        Parameters(_params): Parameters<ClaimPolicyGetParams>,
    ) -> Result<Json<ClaimPolicyGetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_enrichment_claim_policy_get")?;
        self.run_claim_policy_get()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Declares the board attachment size limit (orch-only).
    #[tool(
        name = "hylla_settings_attachment_limits_set",
        description = "Orch-only: declares the largest file, in bytes (max_bytes > 0), a board card may attach or read back."
    )]
    async fn hylla_settings_attachment_limits_set_tool(
        &self,
        Parameters(params): Parameters<AttachmentLimitsDto>,
    ) -> Result<Json<AttachmentLimitsSetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_attachment_limits_set")?;
        self.run_attachment_limits_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads the board attachment size limit (orch-only).
    #[tool(
        name = "hylla_settings_attachment_limits_get",
        description = "Orch-only: reads the declared board attachment size limit; absent means every attach and read refuses."
    )]
    async fn hylla_settings_attachment_limits_get_tool(
        &self,
        Parameters(_params): Parameters<AttachmentLimitsGetParams>,
    ) -> Result<Json<AttachmentLimitsGetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_attachment_limits_get")?;
        self.run_attachment_limits_get()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Changes user-read sync through the settings approval gate.
    #[tool(
        name = "hylla_settings_notice_read_sync_set",
        description = "Orch-only: declares notices.read_sync. When sync is true, opening an item clears its bubbles on all devices; false keeps reads per device. Waits for the person's approval."
    )]
    async fn hylla_settings_notice_read_sync_set_tool(
        &self,
        Parameters(params): Parameters<NoticeReadSyncDto>,
    ) -> Result<Json<NoticeReadSyncSetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_notice_read_sync_set")?;
        self.run_notice_read_sync_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    #[tool(
        name = "hylla_settings_notice_read_sync_get",
        description = "Orch-only: reads the declared notices.read_sync preference; absence is explicit."
    )]
    async fn hylla_settings_notice_read_sync_get_tool(
        &self,
        Parameters(_params): Parameters<NoticeReadSyncGetParams>,
    ) -> Result<Json<NoticeReadSyncGetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_notice_read_sync_get")?;
        self.run_notice_read_sync_get()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Declares how a board view keeps up (orch-only).
    #[tool(
        name = "hylla_settings_board_sync_set",
        description = "Orch-only: declares board.sync, how an open board view (desktop or phone) keeps up: mark_poll_ms, how often it asks whether the board moved (> 0), and archived_page_bytes, the most bytes of cards one Archived lane page carries (> 0)."
    )]
    async fn hylla_settings_board_sync_set_tool(
        &self,
        Parameters(params): Parameters<BoardSyncDto>,
    ) -> Result<Json<BoardSyncSetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_board_sync_set")?;
        self.run_board_sync_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads how a board view keeps up (orch-only).
    #[tool(
        name = "hylla_settings_board_sync_get",
        description = "Orch-only: reads board.sync, how often an open board view asks whether the board moved and how large an Archived lane page is; absent means board views refuse to keep up."
    )]
    async fn hylla_settings_board_sync_get_tool(
        &self,
        Parameters(_params): Parameters<BoardSyncGetParams>,
    ) -> Result<Json<BoardSyncGetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_board_sync_get")?;
        self.run_board_sync_get()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Declares how long a session stays in the recipient picker (orch-only).
    #[tool(
        name = "hylla_settings_board_sessions_set",
        description = "Orch-only: declares how many whole days (shown_days >= 1) a session stays in the board's recipient picker after it last connected."
    )]
    async fn hylla_settings_board_sessions_set_tool(
        &self,
        Parameters(params): Parameters<BoardSessionsDto>,
    ) -> Result<Json<BoardSessionsSetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_board_sessions_set")?;
        self.run_board_sessions_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads how long a session stays in the recipient picker (orch-only).
    #[tool(
        name = "hylla_settings_board_sessions_get",
        description = "Orch-only: reads how many days a session stays in the board's recipient picker; absent means the picker refuses to list sessions."
    )]
    async fn hylla_settings_board_sessions_get_tool(
        &self,
        Parameters(_params): Parameters<BoardSessionsGetParams>,
    ) -> Result<Json<BoardSessionsGetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_board_sessions_get")?;
        self.run_board_sessions_get()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Replaces the whole board queue declaration (orch-only).
    #[tool(
        name = "hylla_settings_board_queue_set",
        description = "Orch-only: replaces the whole board.queue declaration: states, eligible_columns, released_columns, quiet_seconds, owed_check_seconds, triggers, writes_as and holds_by. Only a serve started with --board-channel under the current holds_by may ask; the person still decides. owed_check_seconds is also how soon a column turning public is heard of, since that settings write sends nothing: a serve's next look tells a row it brought into sight, when that row has no offer. A row told before its column went private keeps its offer and is not told again."
    )]
    async fn hylla_settings_board_queue_set_tool(
        &self,
        Parameters(params): Parameters<BoardQueueDto>,
    ) -> Result<Json<BoardQueueSetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_board_queue_set")?;
        self.run_board_queue_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads the declared board queue without a fallback.
    #[tool(
        name = "hylla_settings_board_queue_get",
        description = "Orch-only: reads board.queue; found=false means queue operations refuse until a declaration is stored."
    )]
    async fn hylla_settings_board_queue_get_tool(
        &self,
        Parameters(_params): Parameters<BoardQueueGetParams>,
    ) -> Result<Json<BoardQueueGetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_board_queue_get")?;
        self.run_board_queue_get()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads the concept-link thresholds and budget (orch-only, read-only).
    #[tool(
        name = "hylla_settings_concept_analogy_policy_get",
        description = "Orch-only: reads concepts.analogy_policy, the per-model embed and judge thresholds (each 0 to 1) and the pair budget hylla_link_corpus runs under; absent means every link run refuses. Set it in Settings > Models > Concept link thresholds or with `hylla settings set concepts.analogy_policy '<row>' --expected '<row as read>'`, where the row as read is what `hylla settings get concepts.analogy_policy` prints (null when none is set)."
    )]
    async fn hylla_settings_concept_analogy_policy_get_tool(
        &self,
        Parameters(_params): Parameters<ConceptAnalogyPolicyGetParams>,
    ) -> Result<Json<ConceptAnalogyPolicyGetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_concept_analogy_policy_get")?;
        self.run_concept_analogy_policy_get()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Validates then persists a per-algo model setting (orch-only).
    #[tool(
        name = "hylla_settings_model_set",
        description = "Orch-only: validates and persists a per-algo model-tiering setting to settings.db."
    )]
    async fn hylla_settings_model_set_tool(
        &self,
        Parameters(params): Parameters<SettingsModelSetParams>,
    ) -> Result<Json<SettingsModelSetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_model_set")?;
        self.run_settings_model_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Fetches one algo's model setting (orch-only).
    #[tool(
        name = "hylla_settings_model_get",
        description = "Orch-only: fetches one algo's model-tiering setting from settings.db."
    )]
    async fn hylla_settings_model_get_tool(
        &self,
        Parameters(params): Parameters<SettingsModelGetParams>,
    ) -> Result<Json<SettingsModelGetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_model_get")?;
        self.run_settings_model_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists every persisted per-algo model setting (orch-only).
    #[tool(
        name = "hylla_settings_model_list",
        description = "Orch-only: lists every persisted per-algo model-tiering setting from settings.db."
    )]
    async fn hylla_settings_model_list_tool(
        &self,
        Parameters(params): Parameters<SettingsModelListParams>,
    ) -> Result<Json<SettingsModelListOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_model_list")?;
        self.run_settings_model_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
    /// Validates and persists a provider declaration (orch-only).
    #[tool(
        name = "hylla_settings_provider_set",
        description = "Orch-only: validates and persists an OpenAI-compatible provider declaration with both request and connection timeouts. key_env_var is a variable NAME, never a credential value."
    )]
    async fn hylla_settings_provider_set_tool(
        &self,
        Parameters(params): Parameters<SettingsProviderSetParams>,
    ) -> Result<Json<SettingsProviderSetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_provider_set")?;
        self.run_settings_provider_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads one provider declaration (orch-only).
    #[tool(
        name = "hylla_settings_provider_get",
        description = "Orch-only: reads one complete OpenAI-compatible provider declaration; absent is explicit."
    )]
    async fn hylla_settings_provider_get_tool(
        &self,
        Parameters(params): Parameters<SettingsProviderGetParams>,
    ) -> Result<Json<SettingsProviderGetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_provider_get")?;
        self.run_settings_provider_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Lists provider declarations (orch-only).
    #[tool(
        name = "hylla_settings_provider_list",
        description = "Orch-only: lists every complete provider declaration, reporting explicit truncation."
    )]
    async fn hylla_settings_provider_list_tool(
        &self,
        Parameters(params): Parameters<SettingsProviderListParams>,
    ) -> Result<Json<SettingsProviderListOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_provider_list")?;
        self.run_settings_provider_list(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Selects a model tier for one direct task (orch-only).
    #[tool(
        name = "hylla_settings_direct_route_set",
        description = "Orch-only: binds a direct task to a models.<algo_id> declaration at global or exact-project scope. No harness fields and no model default."
    )]
    async fn hylla_settings_direct_route_set_tool(
        &self,
        Parameters(params): Parameters<SettingsDirectRouteSetParams>,
    ) -> Result<Json<SettingsDirectRouteSetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_direct_route_set")?;
        self.run_settings_direct_route_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads one direct task's exact-scope binding (orch-only).
    #[tool(
        name = "hylla_settings_direct_route_get",
        description = "Orch-only: reads a direct task binding at one exact scope; absence is explicit and never falls back during a read."
    )]
    async fn hylla_settings_direct_route_get_tool(
        &self,
        Parameters(params): Parameters<SettingsDirectRouteGetParams>,
    ) -> Result<Json<SettingsDirectRouteGetOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_settings_direct_route_get")?;
        self.run_settings_direct_route_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    /// Refuses a zero lease before any write, then reads the row back so the
    /// answer is what a claim will actually run under.
    async fn run_claim_policy_set(
        &self,
        params: ClaimPolicyDto,
    ) -> Result<ClaimPolicySetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let lease_ms =
            std::num::NonZeroU64::new(params.lease_ms).ok_or(SettingsModelToolError::ZeroLease)?;
        db.enrichment_claim_policy_set(&hylla_settings::EnrichmentClaimPolicy {
            lease_ms,
            foreign_submit: params.foreign_submit,
        })
        .await?;
        let stored = db.enrichment_claim_policy().await?.ok_or_else(|| {
            hylla_settings::SettingsError::CorruptRow(format!(
                "settings `{}` absent after a successful write",
                hylla_settings::ENRICHMENT_CLAIM_POLICY_KEY
            ))
        })?;
        Ok(ClaimPolicySetOutput {
            policy: ClaimPolicyDto {
                lease_ms: stored.lease_ms.get(),
                foreign_submit: stored.foreign_submit,
            },
        })
    }

    async fn run_claim_policy_get(&self) -> Result<ClaimPolicyGetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let policy = db.enrichment_claim_policy().await?.map(|p| ClaimPolicyDto {
            lease_ms: p.lease_ms.get(),
            foreign_submit: p.foreign_submit,
        });
        Ok(ClaimPolicyGetOutput {
            found: policy.is_some(),
            policy,
        })
    }

    /// Refuses a zero limit before any write, then reads the row back so the
    /// answer is what the next attach will check against.
    async fn run_attachment_limits_set(
        &self,
        params: AttachmentLimitsDto,
    ) -> Result<AttachmentLimitsSetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let max_bytes = std::num::NonZeroU64::new(params.max_bytes)
            .ok_or(SettingsModelToolError::ZeroMaxBytes)?;
        db.attachment_limits_set(&hylla_settings::AttachmentLimits { max_bytes })
            .await?;
        let stored = db.attachment_limits().await?.ok_or_else(|| {
            hylla_settings::SettingsError::CorruptRow(format!(
                "settings `{}` absent after a successful write",
                hylla_settings::ATTACHMENT_LIMITS_KEY
            ))
        })?;
        Ok(AttachmentLimitsSetOutput {
            limits: AttachmentLimitsDto {
                max_bytes: stored.max_bytes.get(),
            },
        })
    }

    async fn run_attachment_limits_get(
        &self,
    ) -> Result<AttachmentLimitsGetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let limits = db.attachment_limits().await?.map(|l| AttachmentLimitsDto {
            max_bytes: l.max_bytes.get(),
        });
        Ok(AttachmentLimitsGetOutput {
            found: limits.is_some(),
            limits,
        })
    }

    /// Refuses a zero field before any write, then reads the row back so the
    /// answer is what every board view will keep up by.
    async fn run_board_sync_set(
        &self,
        params: BoardSyncDto,
    ) -> Result<BoardSyncSetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let nonzero = |n: u64, field: &'static str| {
            std::num::NonZeroU64::new(n).ok_or(SettingsModelToolError::ZeroBoardSync { field })
        };
        db.board_sync_set(&hylla_settings::BoardSync {
            mark_poll_ms: nonzero(params.mark_poll_ms, "mark_poll_ms")?,
            archived_page_bytes: nonzero(params.archived_page_bytes, "archived_page_bytes")?,
            comment_timeout_ms: nonzero(params.comment_timeout_ms, "comment_timeout_ms")?,
        })
        .await?;
        let stored = db.board_sync().await?.ok_or_else(|| {
            hylla_settings::SettingsError::CorruptRow(format!(
                "settings `{}` absent after a successful write",
                hylla_settings::BOARD_SYNC_KEY
            ))
        })?;
        Ok(BoardSyncSetOutput {
            sync: board_sync_dto(stored),
        })
    }

    async fn run_notice_read_sync_get(
        &self,
    ) -> Result<NoticeReadSyncGetOutput, SettingsModelToolError> {
        let preference = self
            .settings_db()?
            .notice_read_sync()
            .await?
            .map(|value| NoticeReadSyncDto { sync: value.sync });
        Ok(NoticeReadSyncGetOutput {
            found: preference.is_some(),
            preference,
        })
    }

    async fn run_notice_read_sync_set(
        &self,
        params: NoticeReadSyncDto,
    ) -> Result<NoticeReadSyncSetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        db.notice_read_sync_set(&hylla_settings::NoticeReadSync { sync: params.sync })
            .await?;
        let stored = db.notice_read_sync().await?.ok_or_else(|| {
            hylla_settings::SettingsError::CorruptRow(format!(
                "settings `{}` absent after a successful write",
                hylla_settings::NOTICE_READ_SYNC_KEY
            ))
        })?;
        Ok(NoticeReadSyncSetOutput {
            preference: NoticeReadSyncDto { sync: stored.sync },
        })
    }

    async fn run_board_sync_get(&self) -> Result<BoardSyncGetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let sync = db.board_sync().await?.map(board_sync_dto);
        Ok(BoardSyncGetOutput {
            found: sync.is_some(),
            sync,
        })
    }

    /// Writes the window (a window of no days is refused before any write),
    /// then reads it back so the answer is what the picker will use.
    async fn run_board_sessions_set(
        &self,
        params: BoardSessionsDto,
    ) -> Result<BoardSessionsSetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        db.board_sessions_set(&hylla_settings::BoardSessions {
            shown_days: params.shown_days,
        })
        .await?;
        let stored = db.board_sessions().await?.ok_or_else(|| {
            hylla_settings::SettingsError::CorruptRow(format!(
                "settings `{}` absent after a successful write",
                hylla_settings::BOARD_SESSIONS_KEY
            ))
        })?;
        Ok(BoardSessionsSetOutput {
            sessions: BoardSessionsDto {
                shown_days: stored.shown_days,
            },
        })
    }

    async fn run_board_sessions_get(
        &self,
    ) -> Result<BoardSessionsGetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let sessions = db.board_sessions().await?.map(|s| BoardSessionsDto {
            shown_days: s.shown_days,
        });
        Ok(BoardSessionsGetOutput {
            found: sessions.is_some(),
            sessions,
        })
    }

    async fn run_board_queue_set(
        &self,
        params: BoardQueueDto,
    ) -> Result<BoardQueueSetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let queue: hylla_settings::BoardQueue = params.into();
        queue.check()?;
        let names = db.board_names().await?;
        queue.check_names(&names)?;
        // The first declaration has no stored holder, so it names its own. A
        // corrupt row refuses here: `hylla settings set` is the way back.
        let declared = db
            .board_queue()
            .await?
            .map_or_else(|| queue.holds_by.clone(), |stored| stored.holds_by);
        let holder = names.current(&declared);
        if !self
            .board_channel
            .as_ref()
            .is_some_and(|channel| channel.holds_name(holder))
        {
            return Err(SettingsModelToolError::HolderNotBound {
                holder: holder.to_owned(),
            });
        }
        let value =
            serde_json::to_value(&queue).map_err(|source| SettingsModelToolError::Corrupt {
                key: hylla_settings::BOARD_QUEUE_KEY.to_owned(),
                source,
            })?;
        db.setting_set(hylla_settings::BOARD_QUEUE_KEY, &value)
            .await?;
        let stored = db.board_queue().await?.ok_or_else(|| {
            hylla_settings::SettingsError::CorruptRow(format!(
                "settings `{}` absent after a successful write",
                hylla_settings::BOARD_QUEUE_KEY
            ))
        })?;
        Ok(BoardQueueSetOutput {
            queue: stored.into(),
        })
    }

    async fn run_board_queue_get(&self) -> Result<BoardQueueGetOutput, SettingsModelToolError> {
        let queue = self
            .settings_db()?
            .board_queue()
            .await?
            .map(BoardQueueDto::from);
        Ok(BoardQueueGetOutput {
            found: queue.is_some(),
            queue,
        })
    }

    /// A stored row that is not a complete, in-range policy is a loud
    /// internal error, never an empty answer.
    async fn run_concept_analogy_policy_get(
        &self,
    ) -> Result<ConceptAnalogyPolicyGetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let policy = db
            .concept_analogy_policy()
            .await?
            .map(concept_analogy_policy_dto);
        Ok(ConceptAnalogyPolicyGetOutput {
            found: policy.is_some(),
            policy,
        })
    }

    /// Validate (`ZERO` write on reject) → serialize → upsert.
    async fn run_settings_model_set(
        &self,
        params: SettingsModelSetParams,
    ) -> Result<SettingsModelSetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let setting: AlgoModelSetting = params.setting.into();
        // Fail-loud validate BEFORE any write: an invalid setting leaves the
        // `models.<algo_id>` row absent (AC (d)).
        setting.validate(&params.algo_id)?;
        let key = model_setting_key(&params.algo_id);
        let value = serde_json::to_value(&setting).map_err(|source| {
            // A validated AlgoModelSetting always serializes; treat a failure as
            // a corrupt-value path rather than swallowing it.
            SettingsModelToolError::Corrupt {
                key: key.clone(),
                source,
            }
        })?;
        db.setting_set(&key, &value).await?;
        Ok(SettingsModelSetOutput {
            algo_id: params.algo_id,
            stored: true,
        })
    }

    /// Fetch → typed absent-or-present (never a default).
    async fn run_settings_model_get(
        &self,
        params: SettingsModelGetParams,
    ) -> Result<SettingsModelGetOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        let key = model_setting_key(&params.algo_id);
        match db.setting_get(&key).await? {
            Some(entry) => {
                let setting: AlgoModelSetting = serde_json::from_value(entry.value)
                    .map_err(|source| SettingsModelToolError::Corrupt { key, source })?;
                Ok(SettingsModelGetOutput {
                    algo_id: params.algo_id,
                    found: true,
                    setting: Some(setting.into()),
                })
            }
            None => Ok(SettingsModelGetOutput {
                algo_id: params.algo_id,
                found: false,
                setting: None,
            }),
        }
    }

    /// Drain all settings → project `models.*` → apply the
    /// explicit limit (reporting truncation, never a silent cap).
    async fn run_settings_model_list(
        &self,
        params: SettingsModelListParams,
    ) -> Result<SettingsModelListOutput, SettingsModelToolError> {
        let db = self.settings_db()?;
        // Drain ALL settings (limit applied post-projection): the `models.`
        // subset is small, and a SQL-level cap would count non-model rows.
        let listing = db.setting_list(None).await?;
        let mut models = Vec::new();
        for entry in listing.items {
            let Some(algo_id) = strip_model_setting_prefix(&entry.key) else {
                continue;
            };
            let setting: AlgoModelSetting =
                serde_json::from_value(entry.value).map_err(|source| {
                    SettingsModelToolError::Corrupt {
                        key: entry.key.clone(),
                        source,
                    }
                })?;
            models.push(ModelSettingEntry {
                algo_id: algo_id.to_owned(),
                setting: setting.into(),
            });
        }
        let truncated = match params.limit {
            Some(n) if (n as usize) < models.len() => {
                models.truncate(n as usize);
                true
            }
            _ => false,
        };
        Ok(SettingsModelListOutput { models, truncated })
    }
    async fn run_settings_provider_set(
        &self,
        params: SettingsProviderSetParams,
    ) -> Result<SettingsProviderSetOutput, SettingsModelToolError> {
        let setting: ProviderSetting = params.setting.into();
        self.settings_db()?
            .provider_set(&params.provider_id, &setting)
            .await?;
        Ok(SettingsProviderSetOutput {
            provider_id: params.provider_id,
            stored: true,
        })
    }

    async fn run_settings_provider_get(
        &self,
        params: SettingsProviderGetParams,
    ) -> Result<SettingsProviderGetOutput, SettingsModelToolError> {
        let setting = self
            .settings_db()?
            .provider_get(&params.provider_id)
            .await?
            .map(ProviderSettingDto::from);
        Ok(SettingsProviderGetOutput {
            provider_id: params.provider_id,
            found: setting.is_some(),
            setting,
        })
    }

    async fn run_settings_provider_list(
        &self,
        params: SettingsProviderListParams,
    ) -> Result<SettingsProviderListOutput, SettingsModelToolError> {
        let mut providers = Vec::new();
        for entry in self.settings_db()?.setting_list(None).await?.items {
            let Some(provider_id) = strip_provider_setting_prefix(&entry.key) else {
                continue;
            };
            let setting =
                serde_json::from_value::<ProviderSetting>(entry.value).map_err(|source| {
                    SettingsModelToolError::Corrupt {
                        key: entry.key.clone(),
                        source,
                    }
                })?;
            providers.push(ProviderSettingEntry {
                provider_id: provider_id.to_owned(),
                setting: setting.into(),
            });
        }
        let truncated = match params.limit {
            Some(limit) if (limit as usize) < providers.len() => {
                providers.truncate(limit as usize);
                true
            }
            _ => false,
        };
        Ok(SettingsProviderListOutput {
            providers,
            truncated,
        })
    }

    async fn run_settings_direct_route_set(
        &self,
        params: SettingsDirectRouteSetParams,
    ) -> Result<SettingsDirectRouteSetOutput, SettingsModelToolError> {
        let scope = direct_scope(params.scope, params.project.as_deref())?;
        let binding = DirectRouteBinding {
            model_algo_id: params.model_algo_id,
        };
        self.settings_db()?
            .direct_route_set(&scope, &params.task, &binding)
            .await?;
        Ok(SettingsDirectRouteSetOutput {
            task: params.task,
            model_algo_id: binding.model_algo_id,
        })
    }

    async fn run_settings_direct_route_get(
        &self,
        params: SettingsDirectRouteGetParams,
    ) -> Result<SettingsDirectRouteGetOutput, SettingsModelToolError> {
        let scope = direct_scope(params.scope, params.project.as_deref())?;
        let binding = self
            .settings_db()?
            .direct_route_get(&scope, &params.task)
            .await?;
        Ok(SettingsDirectRouteGetOutput {
            task: params.task,
            found: binding.is_some(),
            model_algo_id: binding.map(|binding| binding.model_algo_id),
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_settings::SettingsDb;
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::ScopeBinding;

    /// A serve speaking as `name`, holding the live lock on `lock` when one is named.
    fn bound_as(
        server: HyllaServer,
        dir: &tempfile::TempDir,
        name: &str,
        lock: Option<&str>,
    ) -> HyllaServer {
        let channel = crate::board_channel::BoardChannel::new(
            std::time::Duration::from_millis(1),
            hylla_work::Author::new(name).expect("author"),
            None,
        );
        server.with_board_channel(match lock {
            Some(lock) => channel
                .holding(hylla_settings::claim_board_name(dir.path(), lock).expect("the lock")),
            None => channel,
        })
    }

    fn queue_code(error: SettingsModelToolError) -> serde_json::Value {
        let error: rmcp::ErrorData = error.into();
        assert_eq!(
            error.code,
            rmcp::model::ErrorCode::INVALID_PARAMS,
            "{error:?}"
        );
        error.data.expect("a typed refusal")["hylla_error"].clone()
    }

    /// Only the holder's own live serve may ask, whichever stored name it means.
    /// Each other serve is refused by its code with the row as it was, including
    /// when the row is absent and the declaration names the holder itself.
    #[tokio::test]
    async fn only_the_holders_bound_serve_declares_the_queue() {
        let dir = tempfile::tempdir().expect("locks");
        let shipped = hylla_settings::shipped_board_queue().expect("seed");
        let mut changed = shipped.clone();
        changed.quiet_seconds += 1;
        let dto = BoardQueueDto::from(changed.clone());

        for (what, server) in [
            ("no channel", orch_server().await),
            ("no lock", bound_as(orch_server().await, &dir, "orch", None)),
            (
                "another's serve",
                bound_as(orch_server().await, &dir, "b-x", Some("b-x")),
            ),
            (
                "another's lock",
                bound_as(orch_server().await, &dir, "orch", Some("b-y")),
            ),
        ] {
            let code = queue_code(
                server
                    .run_board_queue_set(dto.clone())
                    .await
                    .expect_err(what),
            );
            assert_eq!(code, serde_json::json!("holder-not-bound"), "{what}");
            let row = server.run_board_queue_get().await.expect("read");
            assert!(!row.found, "{what}: {row:?}");
        }

        let holder = bound_as(orch_server().await, &dir, "orch", Some("orch"));
        assert_eq!(
            holder
                .run_board_queue_set(dto.clone())
                .await
                .expect("the control")
                .queue,
            dto
        );

        // The stored holder decides once there is one, so a declaration cannot
        // name its own holder to get past it.
        let db = holder.settings.as_ref().expect("settings");
        let bystander = bound_as(
            orch_server().await.with_settings(db.clone()),
            &dir,
            "b-z",
            Some("b-z"),
        );
        let mut seize = changed.clone();
        seize.holds_by = "b-z".to_owned();
        let code = queue_code(
            bystander
                .run_board_queue_set(BoardQueueDto::from(seize))
                .await
                .expect_err("not the stored holder"),
        );
        assert_eq!(code, serde_json::json!("holder-not-bound"));
        assert_eq!(db.board_queue().await.expect("read"), Some(changed));
    }

    /// A stored holder under an older name still means the session it reaches: that
    /// session's serve declares, and a serve under the old name's text holds no lock
    /// on it.
    #[tokio::test]
    async fn a_stored_holder_under_an_older_name_means_its_session() {
        let dir = tempfile::tempdir().expect("locks");
        let holder = bound_as(orch_server().await, &dir, "orch", Some("orch"));
        let db = holder.settings.as_ref().expect("settings");
        db.setting_set(
            hylla_settings::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"orchestrator": "orch"}}),
        )
        .await
        .expect("aliases");
        let mut stored = hylla_settings::shipped_board_queue().expect("seed");
        stored.holds_by = "orchestrator".to_owned();
        db.setting_set(
            hylla_settings::BOARD_QUEUE_KEY,
            &serde_json::to_value(&stored).expect("JSON"),
        )
        .await
        .expect("the row");
        let mut changed = stored.clone();
        changed.quiet_seconds += 1;
        let dto = BoardQueueDto::from(changed);

        let old_text = bound_as(
            orch_server().await.with_settings(db.clone()),
            &dir,
            "orchestrator",
            Some("orchestrator"),
        );
        assert_eq!(
            queue_code(
                old_text
                    .run_board_queue_set(dto.clone())
                    .await
                    .expect_err("the lock is on the name it means")
            ),
            serde_json::json!("holder-not-bound")
        );
        assert_eq!(
            holder
                .run_board_queue_set(dto.clone())
                .await
                .expect("the session the stored name means")
                .queue,
            dto
        );
    }

    /// A holder and a writer that aliases make one name are refused as a
    /// declaration, whichever way the alias runs. An unrelated alias passes.
    #[tokio::test]
    async fn a_queue_collapsing_holder_and_writer_through_an_alias_is_refused() {
        let dir = tempfile::tempdir().expect("locks");
        let holder = bound_as(orch_server().await, &dir, "orch", Some("orch"));
        let db = holder.settings.as_ref().expect("settings");
        let dto = BoardQueueDto::from(hylla_settings::shipped_board_queue().expect("seed"));
        for (alias, to) in [("queue", "orch"), ("orch", "queue")] {
            db.setting_set(
                hylla_settings::BOARD_ALIASES_KEY,
                &serde_json::json!({"aliases": {alias: to}}),
            )
            .await
            .expect("aliases");
            let code = queue_code(
                holder
                    .run_board_queue_set(dto.clone())
                    .await
                    .expect_err(alias),
            );
            assert_eq!(code, serde_json::json!("invalid-declaration"), "{alias}");
            assert!(!holder.run_board_queue_get().await.expect("read").found);
        }
        db.setting_set(
            hylla_settings::BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"b-old": "b-new"}}),
        )
        .await
        .expect("aliases");
        holder.run_board_queue_set(dto).await.expect("the control");
    }

    #[tokio::test]
    async fn board_queue_round_trips_custom_states_and_released_trigger_without_fallback() {
        let dir = tempfile::tempdir().expect("locks");
        let server = bound_as(orch_server().await, &dir, "orch", Some("orch"));
        assert_eq!(
            server.run_board_queue_get().await.expect("read"),
            BoardQueueGetOutput {
                found: false,
                queue: None,
            }
        );
        let mut declared = hylla_settings::shipped_board_queue().expect("seed");
        declared.states[0].name = "custom_wait".into();
        declared.triggers = vec![hylla_settings::QueueTrigger::Released];
        let dto = BoardQueueDto::from(declared.clone());
        assert_eq!(hylla_settings::BoardQueue::from(dto.clone()), declared);
        assert_eq!(
            server
                .run_board_queue_set(dto.clone())
                .await
                .expect("set")
                .queue,
            dto
        );
        let mut bad = dto.clone();
        bad.quiet_seconds = 0;
        let error: rmcp::ErrorData = server
            .run_board_queue_set(bad)
            .await
            .expect_err("refused")
            .into();
        assert_eq!(error.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            server.run_board_queue_get().await.expect("read").queue,
            Some(dto)
        );
        let db = server.settings.as_ref().expect("settings");
        db.setting_set(hylla_settings::BOARD_QUEUE_KEY, &serde_json::json!({}))
            .await
            .expect("corrupt");
        assert!(server.run_board_queue_get().await.is_err());
        db.setting_delete(hylla_settings::BOARD_QUEUE_KEY)
            .await
            .expect("remove");
        assert!(!server.run_board_queue_get().await.expect("read").found);
    }

    #[test]
    fn board_queue_wire_requires_the_complete_declaration() {
        let value = serde_json::to_value(hylla_settings::shipped_board_queue().expect("seed"))
            .expect("JSON");
        let dto: BoardQueueDto = serde_json::from_value(value.clone()).expect("whole row");
        assert_eq!(serde_json::to_value(dto).expect("JSON"), value);
        for name in value.as_object().expect("object").keys() {
            let mut missing = value.clone();
            missing.as_object_mut().expect("object").remove(name);
            assert!(
                serde_json::from_value::<BoardQueueDto>(missing).is_err(),
                "{name}"
            );
        }
        let mut unknown = value;
        unknown["typo"] = serde_json::json!(true);
        assert!(serde_json::from_value::<BoardQueueDto>(unknown).is_err());
    }

    fn valid_dto() -> ModelSettingDto {
        ModelSettingDto {
            model: "openrouter/z-ai/glm-5.3-flash".into(),
            reasoning_effort: Some("high".into()),
            max_input_tokens: Some(8000),
            max_batch_tokens: Some(300_000),
            max_batch_items: Some(96),
            max_batch_bytes: Some(400_000),
            embedding_dim: Some(1536),
            request_dimensions: Some(true),
            tokenizer: Some("o200k_base".into()),
            fallback_policy: Some("reject".into()),
            margin: Some(128),
        }
    }

    #[tokio::test]
    async fn provider_round_trip_preserves_every_declaration_and_refuses_bad_bounds() {
        let server = orch_server().await;
        let setting = ProviderSettingDto {
            base_url: "http://127.0.0.1:1/v1".to_owned(),
            auth_mode: "api_key".to_owned(),
            key_env_var: Some("HYLLA_TEST_PROVIDER_KEY".to_owned()),
            timeout_ms: 30000,
            connect_timeout_ms: 5000,
            response_format: Some(r#"{"type":"json_object"}"#.to_owned()),
            request_extra: Some(r#"{"provider":{"order":["fixture"]}}"#.to_owned()),
        };
        server
            .run_settings_provider_set(SettingsProviderSetParams {
                provider_id: "fixture".to_owned(),
                setting: setting.clone(),
            })
            .await
            .expect("provider set");
        let got = server
            .run_settings_provider_get(SettingsProviderGetParams {
                provider_id: "fixture".to_owned(),
            })
            .await
            .expect("provider get");
        assert_eq!(got.setting, Some(setting.clone()));
        assert_eq!(
            server
                .run_settings_provider_list(SettingsProviderListParams { limit: None })
                .await
                .expect("provider list")
                .providers,
            vec![ProviderSettingEntry {
                provider_id: "fixture".to_owned(),
                setting: setting.clone(),
            }]
        );
        let mut bad = setting;
        bad.timeout_ms = 0;
        assert!(
            server
                .run_settings_provider_set(SettingsProviderSetParams {
                    provider_id: "fixture".to_owned(),
                    setting: bad,
                })
                .await
                .is_err()
        );
    }

    #[tokio::test]
    async fn direct_binding_wire_preserves_scope_and_refuses_a_global_project() {
        let server = orch_server().await;
        let set = server
            .run_settings_direct_route_set(SettingsDirectRouteSetParams {
                task: "summarize".to_owned(),
                scope: DirectRouteScopeDto::Project,
                project: Some("/work/one".to_owned()),
                model_algo_id: "summary_model".to_owned(),
            })
            .await
            .expect("set");
        assert_eq!(set.model_algo_id, "summary_model");
        assert_eq!(
            server
                .run_settings_direct_route_get(SettingsDirectRouteGetParams {
                    task: "summarize".to_owned(),
                    scope: DirectRouteScopeDto::Project,
                    project: Some("/work/one".to_owned()),
                })
                .await
                .expect("get")
                .model_algo_id,
            Some("summary_model".to_owned())
        );
        assert!(
            server
                .run_settings_direct_route_set(SettingsDirectRouteSetParams {
                    task: "summarize".to_owned(),
                    scope: DirectRouteScopeDto::Global,
                    project: Some("/work/one".to_owned()),
                    model_algo_id: "summary_model".to_owned(),
                })
                .await
                .is_err()
        );
        let tools = HyllaServer::combined_tool_router().list_all();
        for name in [
            "hylla_settings_provider_set",
            "hylla_settings_provider_get",
            "hylla_settings_provider_list",
            "hylla_settings_direct_route_set",
            "hylla_settings_direct_route_get",
        ] {
            let spec = crate::registry::find(name).expect("registered");
            assert!(tools.iter().any(|tool| tool.name == name), "{name}");
            assert_eq!(
                crate::tools::settings_request::needs_approval(name),
                spec.mutating,
                "writes preserve the person's approval; reads stay reads"
            );
            assert_eq!(spec.authority, crate::registry::AuthorityClass::Sm);
        }
        for (name, expected) in [
            (
                "hylla_settings_provider_set",
                &["base_url", "auth_mode", "key_env_var", "request_extra"][..],
            ),
            (
                "hylla_settings_direct_route_set",
                &["task", "scope", "project", "model_algo_id"][..],
            ),
        ] {
            let tool = tools.iter().find(|tool| tool.name == name).expect("routed");
            let schema = serde_json::to_string(&*tool.input_schema).expect("schema");
            for field in expected {
                assert!(schema.contains(&format!("\"{field}\"")), "{schema}");
            }
            for harness_field in ["argv", "profile_name", "env", "upstream_command"] {
                assert!(
                    !schema.contains(&format!("\"{harness_field}\"")),
                    "{schema}"
                );
            }
        }
    }

    /// An UNBOUND (orch) server backed by real in-memory storage + a real
    /// in-memory settings.db — the orch-equivalent serve every positive test
    /// drills. Unbound = `ScopeBinding::unrestricted()` (authority `None`).
    async fn orch_server() -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let settings = SettingsDb::open_in_memory().await.expect("open settings");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)).with_settings(settings)
    }

    /// AC (e): set → get → list round-trips a valid setting through a REAL
    /// settings.db.
    #[tokio::test]
    async fn set_get_list_round_trip_real_settings_db() {
        let server = orch_server().await;
        let dto = valid_dto();

        let set = server
            .run_settings_model_set(SettingsModelSetParams {
                algo_id: "summaries".into(),
                setting: dto.clone(),
            })
            .await
            .expect("set");
        assert_eq!(set.algo_id, "summaries");
        assert!(set.stored);

        let got = server
            .run_settings_model_get(SettingsModelGetParams {
                algo_id: "summaries".into(),
            })
            .await
            .expect("get");
        assert!(got.found);
        assert_eq!(got.setting, Some(dto.clone()));

        let list = server
            .run_settings_model_list(SettingsModelListParams { limit: None })
            .await
            .expect("list");
        assert!(!list.truncated);
        assert_eq!(list.models.len(), 1);
        assert_eq!(list.models[0].algo_id, "summaries");
        assert_eq!(list.models[0].setting, dto);
    }

    /// S1: a set persists under the CANONICAL `models.<algo>` key (the shared
    /// [`hylla_settings::model_setting_key`]) and NOT the old divergent
    /// `model_settings.<algo>` — and the shared FE-side reader
    /// ([`strip_model_setting_prefix`]) recovers the algo_id from that exact key.
    /// Proves the MCP write path and the FE read path name ONE row.
    #[tokio::test]
    async fn set_persists_under_canonical_key_readable_by_shared_strip() {
        let server = orch_server().await;
        server
            .run_settings_model_set(SettingsModelSetParams {
                algo_id: "summaries".into(),
                setting: valid_dto(),
            })
            .await
            .expect("set");
        let db = server.settings.as_ref().unwrap();
        // Canonical key present; the pre-fix divergent key absent.
        assert!(db.setting_get("models.summaries").await.unwrap().is_some());
        assert!(
            db.setting_get("model_settings.summaries")
                .await
                .unwrap()
                .is_none(),
            "no row may land under the old divergent namespace"
        );
        // The other surface's projection helper recovers the same algo_id.
        assert_eq!(
            strip_model_setting_prefix("models.summaries"),
            Some("summaries")
        );
    }

    /// S4: a typo'd/stale field in the DTO is a LOUD deserialize error, never
    /// silently dropped into a `stored = true` no-op. `deny_unknown_fields`.
    #[test]
    fn unknown_dto_field_is_a_loud_deserialize_error_never_dropped() {
        let err = serde_json::from_value::<ModelSettingDto>(
            serde_json::json!({ "model": "m", "embeddding_dim": 1536 }),
        )
        .expect_err("typo field must fail loud");
        assert!(
            err.to_string().contains("unknown field"),
            "deny_unknown_fields must reject `embeddding_dim`: {err}"
        );
    }

    /// The claim policy round-trips through a real settings.db, and a zero
    /// lease is refused with the prior declaration left in place.
    #[tokio::test]
    async fn claim_policy_set_get_round_trips_and_a_zero_lease_writes_nothing() {
        let server = orch_server().await;
        let absent = server.run_claim_policy_get().await.expect("get");
        assert_eq!(
            absent,
            ClaimPolicyGetOutput {
                found: false,
                policy: None
            }
        );

        let declared = ClaimPolicyDto {
            lease_ms: 90_000,
            foreign_submit: true,
        };
        let set = server
            .run_claim_policy_set(declared)
            .await
            .expect("a positive lease is declared");
        assert_eq!(set.policy, declared);
        let read = server.run_claim_policy_get().await.expect("get");
        assert_eq!(read.policy, Some(declared));
        assert_eq!(
            server
                .settings
                .as_ref()
                .unwrap()
                .enrichment_claim_policy()
                .await
                .unwrap()
                .map(|p| (p.lease_ms.get(), p.foreign_submit)),
            Some((90_000, true)),
            "the row the claim path reads must be the one the tool wrote"
        );

        let err = server
            .run_claim_policy_set(ClaimPolicyDto {
                lease_ms: 0,
                foreign_submit: false,
            })
            .await
            .expect_err("a zero lease holds nothing");
        assert!(matches!(err, SettingsModelToolError::ZeroLease), "{err:?}");
        let wire: rmcp::ErrorData = err.into();
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            server.run_claim_policy_get().await.expect("get").policy,
            Some(declared),
            "a refused set must leave the prior declaration in place"
        );
    }

    /// The attachment limit round-trips through a real settings.db into the
    /// row the attach path reads, and a zero is refused with the prior
    /// declaration left in place.
    #[tokio::test]
    async fn attachment_limits_set_get_round_trips_and_a_zero_writes_nothing() {
        let server = orch_server().await;
        assert_eq!(
            server.run_attachment_limits_get().await.expect("get"),
            AttachmentLimitsGetOutput {
                found: false,
                limits: None
            }
        );
        let declared = AttachmentLimitsDto {
            max_bytes: 5 * 1024 * 1024,
        };
        let set = server
            .run_attachment_limits_set(declared)
            .await
            .expect("a positive limit is declared");
        assert_eq!(set.limits, declared);
        assert_eq!(
            server
                .run_attachment_limits_get()
                .await
                .expect("get")
                .limits,
            Some(declared)
        );
        assert_eq!(
            server
                .settings
                .as_ref()
                .unwrap()
                .attachment_limits()
                .await
                .unwrap()
                .map(|l| l.max_bytes.get()),
            Some(5 * 1024 * 1024),
            "the row the attach path reads must be the one the tool wrote"
        );

        let err = server
            .run_attachment_limits_set(AttachmentLimitsDto { max_bytes: 0 })
            .await
            .expect_err("a zero limit refuses every file");
        assert!(
            matches!(err, SettingsModelToolError::ZeroMaxBytes),
            "{err:?}"
        );
        let wire: rmcp::ErrorData = err.into();
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            server
                .run_attachment_limits_get()
                .await
                .expect("get")
                .limits,
            Some(declared),
            "a refused set must leave the prior declaration in place"
        );

        let tools = HyllaServer::combined_tool_router().list_all();
        let set_tool = tools
            .iter()
            .find(|t| t.name.as_ref() == "hylla_settings_attachment_limits_set")
            .expect("the set tool is served");
        let schema = serde_json::to_string(&*set_tool.input_schema).expect("schema");
        assert!(schema.contains("\"max_bytes\""), "{schema}");
        assert!(
            tools
                .iter()
                .any(|t| t.name.as_ref() == "hylla_settings_attachment_limits_get"),
            "the get tool is served"
        );
    }

    /// `board.sync` round-trips through a real settings.db into the row every
    /// board view reads, and a zero in either field is refused by name with
    /// the prior declaration left in place.
    #[tokio::test]
    async fn board_sync_set_get_round_trips_and_a_zero_writes_nothing() {
        let server = orch_server().await;
        assert_eq!(
            server.run_board_sync_get().await.expect("get"),
            BoardSyncGetOutput {
                found: false,
                sync: None
            }
        );
        let declared = BoardSyncDto {
            mark_poll_ms: 2500,
            archived_page_bytes: 65_536,
            comment_timeout_ms: 73_000,
        };
        assert_eq!(
            server
                .run_board_sync_set(declared)
                .await
                .expect("a whole declaration")
                .sync,
            declared
        );
        let read = server
            .settings
            .as_ref()
            .unwrap()
            .board_sync()
            .await
            .unwrap()
            .expect("the row board views read");
        assert_eq!(
            (read.mark_poll_ms.get(), read.archived_page_bytes.get()),
            (2500, 65_536)
        );
        for (bad, field) in [
            (
                BoardSyncDto {
                    mark_poll_ms: 0,
                    ..declared
                },
                "mark_poll_ms",
            ),
            (
                BoardSyncDto {
                    archived_page_bytes: 0,
                    ..declared
                },
                "archived_page_bytes",
            ),
            (
                BoardSyncDto {
                    comment_timeout_ms: 0,
                    ..declared
                },
                "comment_timeout_ms",
            ),
        ] {
            let err = server
                .run_board_sync_set(bad)
                .await
                .expect_err("a zero is refused");
            assert!(
                matches!(err, SettingsModelToolError::ZeroBoardSync { field: f } if f == field),
                "{err:?}"
            );
            let wire: rmcp::ErrorData = err.into();
            assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        }
        assert_eq!(
            server.run_board_sync_get().await.expect("get").sync,
            Some(declared),
            "a refused set must leave the prior declaration in place"
        );
        let tools = HyllaServer::combined_tool_router().list_all();
        for name in [
            "hylla_settings_board_sync_set",
            "hylla_settings_board_sync_get",
        ] {
            assert!(
                tools.iter().any(|t| t.name.as_ref() == name),
                "{name} is served"
            );
        }
    }

    #[tokio::test]
    async fn notice_read_sync_round_trips_through_real_settings() {
        let server = orch_server().await;
        let db = server.settings_db().expect("settings");
        assert_eq!(
            server.run_notice_read_sync_get().await.expect("absent"),
            NoticeReadSyncGetOutput {
                found: false,
                preference: None
            }
        );
        let output = server
            .run_notice_read_sync_set(NoticeReadSyncDto { sync: false })
            .await
            .expect("set");
        assert!(!output.preference.sync);
        assert_eq!(
            db.notice_read_sync().await.expect("stored"),
            Some(hylla_settings::NoticeReadSync { sync: false })
        );
        assert_eq!(
            server.run_notice_read_sync_get().await.expect("get"),
            NoticeReadSyncGetOutput {
                found: true,
                preference: Some(NoticeReadSyncDto { sync: false })
            }
        );
        for malformed in [
            serde_json::json!({}),
            serde_json::json!({"sync": "yes"}),
            serde_json::json!({"sync": true, "extra": 1}),
        ] {
            assert!(serde_json::from_value::<NoticeReadSyncDto>(malformed).is_err());
        }
        let tools = HyllaServer::combined_tool_router().list_all();
        for name in [
            "hylla_settings_notice_read_sync_set",
            "hylla_settings_notice_read_sync_get",
        ] {
            assert!(
                tools.iter().any(|tool| tool.name.as_ref() == name),
                "{name} is served"
            );
        }
    }

    /// The picker's window round-trips through a real settings.db into the
    /// row the board reads; a window of no days is refused as the caller's
    /// own declaration, with the prior window left in place; both tools are
    /// served.
    #[tokio::test]
    async fn board_sessions_set_get_round_trips_and_zero_days_writes_nothing() {
        let server = orch_server().await;
        assert_eq!(
            server.run_board_sessions_get().await.expect("get"),
            BoardSessionsGetOutput {
                found: false,
                sessions: None
            }
        );
        let declared = BoardSessionsDto { shown_days: 3 };
        assert_eq!(
            server
                .run_board_sessions_set(declared)
                .await
                .expect("set")
                .sessions,
            declared
        );
        assert_eq!(
            server
                .settings
                .as_ref()
                .unwrap()
                .board_sessions()
                .await
                .unwrap()
                .map(|s| s.shown_days),
            Some(3),
            "the row the board reads must be the one the tool wrote"
        );
        let err = server
            .run_board_sessions_set(BoardSessionsDto { shown_days: 0 })
            .await
            .expect_err("no days lists no session");
        let wire: rmcp::ErrorData = err.into();
        assert_eq!(wire.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            server.run_board_sessions_get().await.expect("get").sessions,
            Some(declared)
        );
        let tools = HyllaServer::combined_tool_router().list_all();
        for wire in [
            "hylla_settings_board_sessions_set",
            "hylla_settings_board_sessions_get",
        ] {
            assert!(
                tools.iter().any(|t| t.name.as_ref() == wire),
                "{wire} is served"
            );
        }
    }

    /// The thresholds get answers a typed absent, then exactly the row the
    /// linker reads once it is declared, and a corrupt row is an error, never
    /// an absent. Only a get is served: the set waits for the approval gate.
    #[tokio::test]
    async fn concept_analogy_policy_get_reads_the_linker_row_and_no_set_is_served() {
        let server = orch_server().await;
        assert_eq!(
            server.run_concept_analogy_policy_get().await.expect("get"),
            ConceptAnalogyPolicyGetOutput {
                found: false,
                policy: None
            }
        );
        let db = server.settings.as_ref().expect("a settings store");
        db.concept_analogy_policy_set(
            serde_json::json!({
                "thresholds": {
                    "text-embedding-3-small": {"embed": 0.25, "judge": 0.0},
                    "judge-model": {"embed": 0.0, "judge": 0.75},
                },
                "budget": 7,
            }),
            serde_json::Value::Null,
        )
        .await
        .expect("declare");
        let got = server.run_concept_analogy_policy_get().await.expect("get");
        assert_eq!(
            got,
            ConceptAnalogyPolicyGetOutput {
                found: true,
                policy: Some(ConceptAnalogyPolicyDto {
                    thresholds: [
                        (
                            "judge-model".to_owned(),
                            ConceptModelThresholdsDto {
                                embed: 0.0,
                                judge: 0.75
                            }
                        ),
                        (
                            "text-embedding-3-small".to_owned(),
                            ConceptModelThresholdsDto {
                                embed: 0.25,
                                judge: 0.0
                            }
                        ),
                    ]
                    .into_iter()
                    .collect(),
                    budget: 7,
                }),
            }
        );
        db.setting_set(
            hylla_config::CONCEPT_ANALOGY_POLICY_KEY,
            &serde_json::json!({"thresholds": {}, "budget": 0}),
        )
        .await
        .expect("a raw write past the check");
        let err = server
            .run_concept_analogy_policy_get()
            .await
            .expect_err("a corrupt row is not an absent one");
        let wire: rmcp::ErrorData = err.into();
        assert_eq!(wire.code, rmcp::model::ErrorCode::INTERNAL_ERROR);

        let tools = HyllaServer::combined_tool_router().list_all();
        let get = tools
            .iter()
            .find(|t| t.name.as_ref() == "hylla_settings_concept_analogy_policy_get")
            .expect("the get is served");
        // The command it names must run as written: the CLI refuses a set
        // without --expected.
        let doc = get.description.as_deref().unwrap_or_default();
        assert!(
            doc.contains(
                "`hylla settings set concepts.analogy_policy '<row>' --expected '<row as read>'`"
            ),
            "{doc}"
        );
        assert!(
            !tools.iter().any(|t| t
                .name
                .as_ref()
                .starts_with("hylla_settings_concept_analogy_policy_set")),
            "no set is served before the approval gate"
        );
    }

    /// AC (e) cont.: get on an unset algo is a typed absent, never a default.
    #[tokio::test]
    async fn get_missing_algo_is_typed_absent() {
        let server = orch_server().await;
        let got = server
            .run_settings_model_get(SettingsModelGetParams {
                algo_id: "nope".into(),
            })
            .await
            .expect("get");
        assert!(!got.found);
        assert_eq!(got.setting, None);
    }

    /// AC (d): an INVALID `fallback_policy` fails typed with ZERO row written.
    #[tokio::test]
    async fn invalid_fallback_policy_is_typed_error_and_writes_no_row() {
        let server = orch_server().await;
        let mut dto = valid_dto();
        dto.fallback_policy = Some("obliterate".into());
        let err = server
            .run_settings_model_set(SettingsModelSetParams {
                algo_id: "summaries".into(),
                setting: dto,
            })
            .await
            .expect_err("invalid policy must fail");
        assert!(matches!(err, SettingsModelToolError::Invalid(_)));
        // Row ABSENT — validate ran before setting_set.
        let got = server
            .run_settings_model_get(SettingsModelGetParams {
                algo_id: "summaries".into(),
            })
            .await
            .expect("get");
        assert!(!got.found, "no row may exist after a rejected set");
    }

    /// AC (d): a non-positive cap fails typed with ZERO row written.
    #[tokio::test]
    async fn non_positive_cap_is_typed_error_and_writes_no_row() {
        let server = orch_server().await;
        let mut dto = valid_dto();
        dto.max_input_tokens = Some(0);
        let err = server
            .run_settings_model_set(SettingsModelSetParams {
                algo_id: "summaries".into(),
                setting: dto,
            })
            .await
            .expect_err("cap<=0 must fail");
        assert!(matches!(err, SettingsModelToolError::Invalid(_)));
        assert!(
            server
                .settings
                .as_ref()
                .unwrap()
                .setting_get("models.summaries")
                .await
                .unwrap()
                .is_none(),
            "cap<=0 must leave the row absent"
        );
    }

    /// AC (d): a bad `algo_id` (uppercase) fails typed via `validate_algo_id`
    /// with ZERO row written.
    #[tokio::test]
    async fn bad_algo_id_is_typed_error_and_writes_no_row() {
        let server = orch_server().await;
        let err = server
            .run_settings_model_set(SettingsModelSetParams {
                algo_id: "Summaries".into(),
                setting: valid_dto(),
            })
            .await
            .expect_err("uppercase algo_id must fail");
        assert!(matches!(err, SettingsModelToolError::Invalid(_)));
        assert!(
            server
                .settings
                .as_ref()
                .unwrap()
                .setting_list(None)
                .await
                .unwrap()
                .items
                .is_empty(),
            "bad algo_id must write no row"
        );
    }

    /// Fail-loud: a server with NO settings.db wired refuses with the typed
    /// [`SettingsModelToolError::SettingsNotConfigured`] (orch gate passes on an
    /// unbound serve, then the missing handle is the loud failure).
    #[tokio::test]
    async fn no_settings_db_is_typed_fail_loud() {
        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let err = server
            .run_settings_model_get(SettingsModelGetParams {
                algo_id: "summaries".into(),
            })
            .await
            .expect_err("no settings.db must fail loud");
        assert!(matches!(err, SettingsModelToolError::SettingsNotConfigured));
    }

    /// NO SILENT CAPS (§1.1.22): default `list` drains every model row; an
    /// explicit `limit` under the row count truncates AND reports it.
    #[tokio::test]
    async fn list_default_drains_and_explicit_limit_reports_truncation() {
        let server = orch_server().await;
        for algo in ["a", "b", "c"] {
            server
                .run_settings_model_set(SettingsModelSetParams {
                    algo_id: algo.into(),
                    setting: valid_dto(),
                })
                .await
                .expect("set");
        }
        let full = server
            .run_settings_model_list(SettingsModelListParams { limit: None })
            .await
            .expect("full list");
        assert_eq!(full.models.len(), 3);
        assert!(!full.truncated);

        let capped = server
            .run_settings_model_list(SettingsModelListParams { limit: Some(2) })
            .await
            .expect("capped list");
        assert_eq!(capped.models.len(), 2);
        assert!(capped.truncated, "explicit limit must report truncation");
    }

    /// AC (f): the three settings tools appear in the GENERATED tool docs
    /// (SPEC §1.1.26), driven from `registry::REGISTRY`.
    #[test]
    fn generated_docs_include_the_settings_family() {
        let docs = crate::view::generate_docs();
        for wire in [
            "hylla_settings_model_set",
            "hylla_settings_model_get",
            "hylla_settings_model_list",
        ] {
            assert!(docs.contains(&format!("`{wire}`")), "docs missing {wire}");
        }
    }

    /// The generated param SCHEMAS (the machine-facing doc surface) expose each
    /// tool's own params off the live router.
    #[test]
    fn generated_tool_schemas_expose_each_settings_tools_params() {
        let tools = HyllaServer::combined_tool_router().list_all();
        for (wire, params) in [
            ("hylla_settings_model_set", &["algo_id", "setting"][..]),
            ("hylla_settings_model_get", &["algo_id"][..]),
            ("hylla_settings_model_list", &["limit"][..]),
        ] {
            let tool = tools
                .iter()
                .find(|t| t.name.as_ref() == wire)
                .unwrap_or_else(|| panic!("router missing {wire}"));
            let schema =
                serde_json::to_string(&*tool.input_schema).expect("input_schema serializes");
            for param in params {
                assert!(
                    schema.contains(&format!("\"{param}\"")),
                    "{wire} schema missing param {param}: {schema}"
                );
            }
        }
    }

    /// SPEC §1.1.7 per-tool: a `tools_deny`-ed wire name is rejected at the scope
    /// gate before the orch/settings path (proven on an UNBOUND server so the
    /// refusal is the scope gate, not the orch-only gate).
    #[tokio::test]
    async fn denied_scope_rejects_settings_set_before_settings_db() {
        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let mut scope = ScopeBinding::unrestricted();
        scope.tools_deny = ["hylla_settings_model_set"]
            .into_iter()
            .map(String::from)
            .collect();
        let server = HyllaServer::new(scope, Arc::new(storage));
        let Err(err) = server
            .hylla_settings_model_set_tool(Parameters(SettingsModelSetParams {
                algo_id: "summaries".into(),
                setting: valid_dto(),
            }))
            .await
        else {
            panic!("denied set tool must reject");
        };
        assert!(err.message.contains("hylla_settings_model_set"));
    }
}
