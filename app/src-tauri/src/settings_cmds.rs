//! Tauri settings commands: `settings.db`'s harness-profile + prompt-template
//! CRUD surfaces (the declared harness tuple, the prompt registry),
//! plus the DECLARATION doors for workflow definitions and agent routes — the
//! product surfaces a user declares an orchestration through instead of
//! hand-writing `settings.db`.
//!
//! Thin `#[tauri::command]` wrappers over [`hylla_settings::SettingsDb`],
//! mirroring the HTTP shims in `hylla-fe-api`'s devserver so the Tauri app and
//! the Playwright devserver expose ONE settings vocabulary. `OutputMode` /
//! `ApiAuthMode` carry no serde, so the wire uses lowercase string tokens
//! (`as_str` out, [`parse_output_mode`]/[`parse_auth_mode`] in); an unknown token is a typed
//! IPC `Err`, never a silent default-coerce (the fail-loud rule).
//!
//! SECURITY (acceptance-2): the wire harness type
//! ([`HarnessProfileWire`]) carries the API-key env-var NAME
//! ([`HarnessProfileWire::api_key_env_var`]) and NEVER a secret value — proven
//! at compile time by the test `wire_has_no_secret_value_field` (a total
//! destructure that a future value field would break). The library mirrors this
//! at the type + schema level (`hylla_settings::harness::no_secret_value_field`).
//!
//! WHY a donor for upsert: [`HarnessProfile::updated_at`] is a
//! `time::OffsetDateTime`, but `time` is only a TRANSITIVE dep here (can't be
//! named to construct a value). `harness_upsert` restamps `updated_at = now()`
//! regardless, so the wire→profile step copies the field from a startup-captured
//! donor row ([`crate::hylla::HyllaState::harness_ts_donor`]); the value is
//! overwritten before it ever reaches storage. Output uses the inherent
//! `unix_timestamp()` accessor (no import needed) for the same reason.
//!
//! Each command is a one-liner over a plain `*_impl` fn taking `&SettingsDb`
//! (harness upsert also a `&HarnessProfile` donor) so the bodies stay
//! unit-testable against a real in-memory `settings.db` without booting Tauri —
//! the `crate::trust` module's off-Tauri-testable pattern.

use std::collections::BTreeMap;

use camino::Utf8PathBuf;
use hylla_config::{AlgoModelSetting, ProviderSetting};
use hylla_fe_api::board_control;
use hylla_fe_api::board_search::BoardSearchRefusalWire;
use hylla_fe_api::work_board::{
    kanban_board, kanban_board_graph, kanban_board_mark, kanban_card_archive,
    kanban_card_delete_settled, kanban_card_graph, kanban_card_move, kanban_card_now,
};
use hylla_fe_api::{
    ArchivedLaneRequest, Author, BoardColumnRequest, BoardTagRequest, CardArchiveRequest,
    CardChangeOutcome, CardDeleteOutcome, CardDeleteRequest, CardEditRequest, CardMoveOutcome,
    CardMoveRequest, CardPinRequest, CardStyleRequest, KanbanBoard, KanbanBoardGraph,
    KanbanBoardMark, KanbanCardGraph, KanbanCardRead, KanbanCardVersion, KanbanColumn,
    WorkflowEvent, WorkflowEventPage,
};
use hylla_settings::{
    model_setting_key, strip_model_setting_prefix, AgentRouteRow, ApiAuthMode,
    EnrichmentClaimPolicy, EventRow, HarnessProfile, OutputMode, ProviderRowFault,
    ProviderSettingError, SettingsDb, WorkbenchLayout,
};
use hylla_workflow::{WorkflowDefinition, WorkflowPersistError};
use tauri::State;

use crate::hylla::HyllaState;

/// The full harness tuple on the wire, enum fields as
/// lowercase string tokens. `updated_at` (Unix seconds) is OUTPUT-only —
/// `harness_upsert` restamps it, so any inbound value is ignored.
///
/// There is deliberately NO api-key VALUE field: `api_key_env_var` is the NAME
/// of the env var a run reads its key from (the secrets rule). Adding a value field
/// would break the test `wire_has_no_secret_value_field`'s total destructure.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct HarnessProfileWire {
    /// Primary key: profile name (`claude`, `codex`, `omp`, …).
    pub name: String,
    /// Full declared argument vector, `argv[0]` = program. Crosses the IPC
    /// boundary as a JSON array and is NEVER joined/shell-split — a join+split
    /// round trip would silently tear any element containing a space.
    #[serde(default)]
    pub argv: Vec<String>,
    /// Environment overrides.
    #[serde(default)]
    pub env: BTreeMap<String, String>,
    /// Variable NAMES the spawn passes from its environment. Required: the
    /// write replaces the row, so an omitted field would silently clear the
    /// pass-through.
    pub env_names: Vec<String>,
    /// Working dir; `None` = per-run tmp dir, so runs stay isolated.
    #[serde(default)]
    pub cwd: Option<String>,
    /// Config dir seeded with a clean MCP profile.
    pub config_dir: String,
    /// Optional MCP seed config; `None` = no seed.
    #[serde(default)]
    pub mcp_seed: Option<serde_json::Value>,
    /// stdout parse mode wire token (`json` / `jsonl` / `text`).
    pub output_mode: String,
    /// Per-run timeout in ms; MUST be `> 0` (crate rejects `0`, fail-loud).
    pub timeout_ms: u64,
    /// Auth mode wire token (`subscription` / `api_key` / `none`).
    pub api_auth_mode: String,
    /// NAME of the env var holding the API key — NEVER the value; `None` for
    /// subscription and credential-less auth.
    #[serde(default)]
    pub api_key_env_var: Option<String>,
    /// Override base URL; `None` = harness default.
    #[serde(default)]
    pub api_base_url: Option<String>,
    /// Last-write time (Unix seconds), OUTPUT-only (restamped on upsert).
    #[serde(default)]
    pub updated_at: i64,
}

/// One prompt-template row on the wire; `updated_at` = Unix seconds.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct PromptTemplateWire {
    /// User-named group half of the `(prompt_group, node_type, action)` key.
    /// Carried so the FE can tell two groups' bodies apart; without it the axis
    /// is invisible to the desktop surface.
    pub prompt_group: String,
    /// Node type half of the `(node_type, action)` key.
    pub node_type: String,
    /// Action half of the `(node_type, action)` key.
    pub action: String,
    /// The template body.
    pub template: String,
    /// Last-write time (Unix seconds).
    #[serde(default)]
    pub updated_at: i64,
}

/// Wire token → [`OutputMode`], read with the crate's own declared vocabulary so the desktop
/// and the stored row cannot disagree. An unknown token is the caller's input error, worded as
/// one, never the stored-row corruption the crate's parser reports.
fn parse_output_mode(s: &str) -> Result<OutputMode, String> {
    OutputMode::declared(s).ok_or_else(|| {
        format!("unknown output_mode {s:?} (expected \"json\", \"jsonl\", or \"text\")")
    })
}

/// Wire token → [`ApiAuthMode`], on [`parse_output_mode`]'s contract.
fn parse_auth_mode(s: &str) -> Result<ApiAuthMode, String> {
    ApiAuthMode::declared(s).ok_or_else(|| {
        format!("unknown api_auth_mode {s:?} (expected \"subscription\", \"api_key\", or \"none\")")
    })
}

/// Projects a stored [`HarnessProfile`] to its wire form (enums stringified,
/// `updated_at` as Unix seconds via the inherent accessor).
fn to_wire_profile(p: HarnessProfile) -> HarnessProfileWire {
    HarnessProfileWire {
        name: p.name,
        argv: p.argv,
        env: p.env,
        env_names: p.env_names,
        cwd: p.cwd.map(Utf8PathBuf::into_string),
        config_dir: p.config_dir.into_string(),
        mcp_seed: p.mcp_seed,
        output_mode: p.output_mode.as_str().into(),
        timeout_ms: p.timeout_ms,
        api_auth_mode: p.api_auth_mode.as_str().into(),
        api_key_env_var: p.api_key_env_var,
        api_base_url: p.api_base_url,
        updated_at: p.updated_at.unix_timestamp(),
    }
}

/// Wire → [`HarnessProfile`]. Unknown enum tokens fail loud; `updated_at` is
/// copied from `donor` (the un-nameable `OffsetDateTime` workaround) and is
/// overwritten by `harness_upsert`'s restamp before it reaches storage.
fn from_wire_profile(
    wire: HarnessProfileWire,
    donor: &HarnessProfile,
) -> Result<HarnessProfile, String> {
    Ok(HarnessProfile {
        name: wire.name,
        argv: wire.argv,
        env: wire.env,
        env_names: wire.env_names,
        cwd: wire.cwd.map(Utf8PathBuf::from),
        config_dir: Utf8PathBuf::from(wire.config_dir),
        mcp_seed: wire.mcp_seed,
        output_mode: parse_output_mode(&wire.output_mode)?,
        timeout_ms: wire.timeout_ms,
        api_auth_mode: parse_auth_mode(&wire.api_auth_mode)?,
        api_key_env_var: wire.api_key_env_var,
        api_base_url: wire.api_base_url,
        updated_at: donor.updated_at,
    })
}

/// Projects a stored [`hylla_settings::PromptTemplate`] to its wire form.
fn to_wire_prompt(p: hylla_settings::PromptTemplate) -> PromptTemplateWire {
    PromptTemplateWire {
        prompt_group: p.prompt_group.as_str().to_owned(),
        node_type: p.node_type,
        action: p.action,
        template: p.template,
        updated_at: p.updated_at.unix_timestamp(),
    }
}

// --- harness ----------------------------------------------------------------

/// Off-Tauri core of [`hylla_harness_list`]: every profile, fully drained
/// (harness sets are small — no `limit`, so no cap to report).
async fn harness_list_impl(settings: &SettingsDb) -> Result<Vec<HarnessProfileWire>, String> {
    let listing = settings
        .harness_list(None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(listing.items.into_iter().map(to_wire_profile).collect())
}

/// Lists every harness profile ordered by name (fully drained) for the FE's
/// harness settings screen.
#[tauri::command]
pub async fn hylla_harness_list(
    state: State<'_, HyllaState>,
) -> Result<Vec<HarnessProfileWire>, String> {
    harness_list_impl(state.settings()).await
}

/// Off-Tauri core of [`hylla_harness_upsert`]: parses enum tokens (fail-loud on
/// unknown) then upserts. Zero `timeout_ms` is rejected by the crate before any
/// write ([`hylla_settings::SettingsError::InvalidTimeout`]).
async fn harness_upsert_impl(
    settings: &SettingsDb,
    donor: &HarnessProfile,
    wire: HarnessProfileWire,
) -> Result<(), String> {
    let profile = from_wire_profile(wire, donor)?;
    settings
        .harness_upsert(&profile)
        .await
        .map_err(|e| e.to_string())
}

/// Upserts a harness profile (upsert on `name`). Unknown `output_mode` /
/// `api_auth_mode` token or `timeout_ms == 0` fails loud; no secret VALUE is
/// ever accepted (the wire carries only the key env-var NAME).
#[tauri::command]
pub async fn hylla_harness_upsert(
    state: State<'_, HyllaState>,
    profile: HarnessProfileWire,
) -> Result<(), String> {
    harness_upsert_impl(state.settings(), state.harness_ts_donor(), profile).await
}

/// Off-Tauri core of [`hylla_harness_delete`]; `true` iff a row was removed.
async fn harness_delete_impl(settings: &SettingsDb, name: &str) -> Result<bool, String> {
    settings
        .harness_delete(name)
        .await
        .map_err(|e| e.to_string())
}

/// Deletes the harness profile called `name`; returns `true` if one was
/// removed, `false` if it was already absent.
#[tauri::command]
pub async fn hylla_harness_delete(
    state: State<'_, HyllaState>,
    name: String,
) -> Result<bool, String> {
    harness_delete_impl(state.settings(), &name).await
}

// --- prompt -----------------------------------------------------------------

/// Wire group → the key a single-row repo call uses.
///
/// Every keyed command REQUIRES the group: no component is picked for a caller
/// who named none. An unusable name is a loud error: coercing it to another
/// group would silently serve that group's bodies.
fn wire_group(raw: &str) -> Result<hylla_settings::ProfileName, String> {
    hylla_settings::ProfileName::parse(raw).map_err(|e| e.to_string())
}

/// Off-Tauri core of [`hylla_prompt_list`]: one group's templates, or — with
/// `group = None` — every group. Fully drained, so there is no cap to report.
async fn prompt_list_impl(
    settings: &SettingsDb,
    group: Option<&hylla_settings::ProfileName>,
) -> Result<Vec<PromptTemplateWire>, String> {
    let listing = settings
        .prompt_list(group, None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(listing.items.into_iter().map(to_wire_prompt).collect())
}

/// Lists prompt templates ordered by `(prompt_group, node_type, action)` (fully
/// drained) for the FE's prompt registry screen. An omitted `prompt_group`
/// spans EVERY group, which is what enumerating the whole registry needs.
#[tauri::command]
pub async fn hylla_prompt_list(
    state: State<'_, HyllaState>,
    prompt_group: Option<String>,
) -> Result<Vec<PromptTemplateWire>, String> {
    let group = match prompt_group.as_deref() {
        Some(s) => Some(hylla_settings::ProfileName::parse(s).map_err(|e| e.to_string())?),
        None => None,
    };
    prompt_list_impl(state.settings(), group.as_ref()).await
}

/// Off-Tauri core of [`hylla_prompt_upsert`], judged against the shipped
/// prompt layer ingest resolves beneath the rows.
async fn prompt_upsert_impl(
    settings: &SettingsDb,
    group: &hylla_settings::ProfileName,
    node_type: &str,
    action: &str,
    template: &str,
) -> Result<(), String> {
    let shipped = hylla_workflow::shipped_prompt_components().map_err(|e| e.to_string())?;
    settings
        .prompt_upsert(shipped, group, node_type, action, template)
        .await
        .map_err(|e| e.to_string())
}

/// Upserts the template for `(prompt_group, node_type, action)` — NO generic
/// fallback exists on read, and no group borrows another group's body.
#[tauri::command]
pub async fn hylla_prompt_upsert(
    state: State<'_, HyllaState>,
    prompt_group: String,
    node_type: String,
    action: String,
    template: String,
) -> Result<(), String> {
    let group = wire_group(&prompt_group)?;
    prompt_upsert_impl(state.settings(), &group, &node_type, &action, &template).await
}

/// Off-Tauri core of [`hylla_prompt_get`]: a key miss is the crate's typed
/// fail-loud `PromptNotFound`, surfaced verbatim — NEVER a silently-substituted
/// default template (the hardcode-nothing rule).
async fn prompt_get_impl(
    settings: &SettingsDb,
    group: &hylla_settings::ProfileName,
    node_type: &str,
    action: &str,
) -> Result<PromptTemplateWire, String> {
    let template = settings
        .prompt_get(group, node_type, action)
        .await
        .map_err(|e| e.to_string())?;
    Ok(to_wire_prompt(template))
}

/// Fetches the template for `(prompt_group, node_type, action)`. A miss is a
/// typed IPC error (fail-loud, exact key in the message) — no generic fallback.
#[tauri::command]
pub async fn hylla_prompt_get(
    state: State<'_, HyllaState>,
    prompt_group: String,
    node_type: String,
    action: String,
) -> Result<PromptTemplateWire, String> {
    let group = wire_group(&prompt_group)?;
    prompt_get_impl(state.settings(), &group, &node_type, &action).await
}

/// Off-Tauri core of [`hylla_prompt_delete`]; `true` iff a row was removed.
async fn prompt_delete_impl(
    settings: &SettingsDb,
    group: &hylla_settings::ProfileName,
    node_type: &str,
    action: &str,
) -> Result<bool, String> {
    settings
        .prompt_delete(group, node_type, action)
        .await
        .map_err(|e| e.to_string())
}

/// Deletes the template for `(prompt_group, node_type, action)`; returns `true`
/// if one was removed. Scoped to the group, so it cannot reach a sibling's body.
#[tauri::command]
pub async fn hylla_prompt_delete(
    state: State<'_, HyllaState>,
    prompt_group: String,
    node_type: String,
    action: String,
) -> Result<bool, String> {
    let group = wire_group(&prompt_group)?;
    prompt_delete_impl(state.settings(), &group, &node_type, &action).await
}

// --- workflow events --------------------------------------------------------

/// [`EventRow`] → serde-pure [`WorkflowEvent`]. Byte-identical to the devserver
/// bin's `event_row_to_wire` (transport parity, K1): the Tauri and HTTP legs
/// project ONE wire shape. `payload` moves as a first-class JSON value — no
/// re-encode, so it round-trips byte-exact (never a double-encoded string).
fn event_row_to_wire(row: EventRow) -> WorkflowEvent {
    WorkflowEvent {
        id: row.id,
        ts_ms: row.ts_ms,
        scope: row.scope,
        run_id: row.run_id,
        workflow: row.workflow,
        step_key: row.step_key,
        name: row.name,
        payload: row.payload,
        caused_by: row.caused_by,
    }
}

/// Off-Tauri core of [`hylla_workflow_events`]: drains `events_after`
/// (event_log.rs:90) and maps rows to the wire shape, mirroring the devserver
/// bin's `fetch_workflow_events` so the two transports stay assertion-parity
/// locked. `truncated` propagates the storage no-silent-cap signal LOUD.
/// Plain fn over `&SettingsDb` = unit-testable without booting Tauri.
async fn workflow_events_impl(
    settings: &SettingsDb,
    after: Option<&str>,
    run_id: Option<&str>,
    limit: Option<usize>,
) -> Result<WorkflowEventPage, String> {
    let listing = settings
        .events_after(after, run_id, limit)
        .await
        .map_err(|e| e.to_string())?;
    Ok(WorkflowEventPage {
        items: listing.items.into_iter().map(event_row_to_wire).collect(),
        truncated: listing.truncated,
    })
}

/// The append-only workflow event log as a cursor-paged page (event_log.rs:90),
/// the Tauri leg of the devserver's `GET /workflow_events`. The FE replays with
/// `after="0"` (or `None`) then polls with the last-seen `id`; `run_id`
/// isolates one run's stream; `limit` reports `truncated` loud (never a silent
/// cap). A driver failure is a typed IPC `Err` string (fail-loud), never a
/// panic.
#[tauri::command]
pub async fn hylla_workflow_events(
    state: State<'_, HyllaState>,
    after: Option<String>,
    run_id: Option<String>,
    limit: Option<usize>,
) -> Result<WorkflowEventPage, String> {
    workflow_events_impl(state.settings(), after.as_deref(), run_id.as_deref(), limit).await
}

/// The Tauri leg of the devserver's `GET /kanban_board`: the board read from
/// `work.db`, columns from the declaration in declared order, each decision
/// `settings.db` holds shown on its request. The phone reads the board
/// through these same commands.
#[tauri::command]
pub async fn hylla_kanban_board(state: State<'_, HyllaState>) -> Result<KanbanBoard, String> {
    kanban_board(
        state.work(),
        state.settings(),
        Some(state.board_sessions()),
        Some(state.card_answer().developer()),
    )
    .await
    .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `GET /kanban_board_mark`: what a board
/// reader polls, moving whenever the board would read differently.
#[tauri::command]
pub async fn hylla_kanban_board_mark(
    state: State<'_, HyllaState>,
) -> Result<KanbanBoardMark, String> {
    #[cfg(feature = "wdio")]
    crate::wdio_fault::board_refresh::check_poll()?;
    kanban_board_mark(state.work(), state.settings(), Some(state.board_sessions()))
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /kanban_board_since`: what changed
/// on the board after the reader's `since`, thread texts left for
/// [`hylla_kanban_card`]. The one board read every board view keeps up by.
#[tauri::command]
pub async fn hylla_kanban_board_since(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::KanbanBoardSinceRequest,
) -> Result<hylla_fe_api::KanbanBoardChanges, String> {
    let changes = hylla_fe_api::board_sync::kanban_board_since(
        state.work(),
        state.settings(),
        Some(state.board_sessions()),
        Some(state.card_answer().developer()),
        &request,
    )
    .await
    .map_err(|e| e.to_string())?;
    #[cfg(feature = "wdio")]
    crate::wdio_fault::board_refresh::observed(&changes);
    Ok(changes)
}

/// The Tauri leg of the devserver's `POST /kanban_archived`: one page of the
/// Archived lane, read only when the lane is opened.
#[tauri::command]
pub async fn hylla_kanban_archived(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::KanbanArchivedRequest,
) -> Result<hylla_fe_api::KanbanArchivedPage, String> {
    hylla_fe_api::board_sync::kanban_archived(
        state.work(),
        state.settings(),
        request.cursor.as_deref(),
    )
    .await
    .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `GET /board_sync_settings`: how a board
/// view keeps up, as `board.sync` declares it.
#[tauri::command]
pub async fn hylla_board_sync_settings(
    state: State<'_, HyllaState>,
) -> Result<hylla_fe_api::BoardSyncDecl, String> {
    hylla_fe_api::board_sync::board_sync_decl(state.settings())
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `GET /board_columns`: the declared columns
/// in declared order, read from settings.db alone, so a surface that needs only
/// the columns never reads the whole board.
#[tauri::command]
pub async fn hylla_board_columns(
    state: State<'_, HyllaState>,
) -> Result<Vec<hylla_fe_api::KanbanColumn>, String> {
    hylla_fe_api::board_delivery::board_columns(state.settings())
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /board_search`: the one board search
/// the MCP and the devserver run too, under the declared `board.search`
/// setting. The phone reaches it through the same command. A refusal carries
/// its kind beside its words, so a screen can say it plainly.
#[tauri::command]
pub async fn hylla_board_search(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::board_search::BoardSearchRequest,
) -> Result<hylla_fe_api::board_search::BoardSearchAnswer, BoardSearchRefusalWire> {
    Ok(hylla_fe_api::board_search::board_search_hosted(
        state.work(),
        state.settings(),
        Some(state.cascade()),
        state.card_answer(),
        request,
    )
    .await?)
}

/// The Tauri leg of the devserver's `POST /board_search_retry`: the person's
/// "Try again" after meaning search failed to get ready. Returns at once; the
/// index is tried in the background, and the next search says how it went.
#[tauri::command]
pub async fn hylla_board_search_retry(state: State<'_, HyllaState>) -> Result<(), String> {
    state.card_answer().retry_meaning_index();
    Ok(())
}

/// The Tauri leg of the devserver's `GET /board_search_settings`: the declared
/// `board.search` setting, `None` when undeclared.
#[tauri::command]
pub async fn hylla_board_search_settings_get(
    state: State<'_, HyllaState>,
) -> Result<Option<hylla_settings::BoardSearchSettings>, BoardSearchRefusalWire> {
    Ok(hylla_fe_api::board_search::board_search_settings(state.settings()).await?)
}

/// The Tauri leg of the devserver's `POST /board_search_settings`: declares
/// how the board is searched. Turning embeddings on resolves the named model
/// and makes the board's vector index first, so a refusal writes nothing; an
/// omitted `embed_comments` keeps the stored value. The answer is the row
/// read back.
#[tauri::command]
pub async fn hylla_board_search_settings_set(
    state: State<'_, HyllaState>,
    settings: hylla_settings::BoardSearchChange,
) -> Result<hylla_settings::BoardSearchSettings, BoardSearchRefusalWire> {
    Ok(hylla_fe_api::board_search::board_search_settings_set(
        state.work(),
        state.settings(),
        Some(state.cascade()),
        settings,
    )
    .await?)
}

/// The Tauri leg of the devserver's `GET /kanban_card`: one card as the board
/// shows it.
#[tauri::command]
pub async fn hylla_kanban_card(
    state: State<'_, HyllaState>,
    card_id: String,
) -> Result<KanbanCardRead, String> {
    #[cfg(feature = "wdio")]
    if crate::wdio_fault::card_read_fails(&card_id) {
        return Err("wdio: owned card read failed once".to_owned());
    }
    #[cfg(feature = "wdio")]
    crate::wdio_fault::hold_comment_read(&card_id).await;
    kanban_card_now(state.work(), state.settings(), &card_id)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `GET /kanban_card_graph`: one card and
/// the cards around it, as the person sees them; `None` when no card the
/// person sees holds the id. The id of a node that is not a card is refused.
#[tauri::command]
pub async fn hylla_kanban_card_graph(
    state: State<'_, HyllaState>,
    card_id: String,
) -> Result<Option<KanbanCardGraph>, String> {
    kanban_card_graph(state.work(), state.settings(), &card_id)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `GET /kanban_board_graph`: every card of
/// the board the person sees and the edges between them; archived cards only
/// when `include_archived` asks.
#[tauri::command]
pub async fn hylla_kanban_board_graph(
    state: State<'_, HyllaState>,
    include_archived: bool,
) -> Result<KanbanBoardGraph, String> {
    kanban_board_graph(state.work(), state.settings(), include_archived)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /card_delete`: deletes a board card
/// with its thread.
#[tauri::command]
pub async fn hylla_card_delete(
    state: State<'_, HyllaState>,
    request: CardDeleteRequest,
) -> Result<CardDeleteOutcome, String> {
    kanban_card_delete_settled(
        state.work(),
        state.settings(),
        &request.card_id,
        &request.card_version,
        &request.thread,
    )
    .await
    .map_err(|e| e.to_string())
}

/// The person a board change typed into this shell is written as.
fn board_person() -> Result<Author, String> {
    Author::new(crate::hylla::DEVELOPER).map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /card_move`: moves a board card to
/// a declared column.
#[tauri::command]
pub async fn hylla_card_move(
    state: State<'_, HyllaState>,
    request: CardMoveRequest,
) -> Result<CardMoveOutcome, String> {
    kanban_card_move(
        state.work(),
        state.settings(),
        &request.card_id,
        &request.card_version,
        &request.column,
        request.position,
        board_person()?,
    )
    .await
    .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /card_archive`: takes a board card
/// off the board, deleting nothing on it.
#[tauri::command]
pub async fn hylla_card_archive(
    state: State<'_, HyllaState>,
    request: CardArchiveRequest,
) -> Result<CardChangeOutcome, String> {
    kanban_card_archive(
        state.work(),
        state.settings(),
        &request.card_id,
        &request.card_version,
        true,
        board_person()?,
    )
    .await
    .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /card_restore`: brings an archived
/// card back to its column.
#[tauri::command]
pub async fn hylla_card_restore(
    state: State<'_, HyllaState>,
    request: CardArchiveRequest,
) -> Result<CardChangeOutcome, String> {
    kanban_card_archive(
        state.work(),
        state.settings(),
        &request.card_id,
        &request.card_version,
        false,
        board_person()?,
    )
    .await
    .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /card_pin`.
#[tauri::command]
pub async fn hylla_card_pin(
    state: State<'_, HyllaState>,
    request: CardPinRequest,
) -> Result<CardChangeOutcome, String> {
    board_control::kanban_card_pin(state.work(), state.settings(), &request, board_person()?)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /draft_get`: the person's draft of
/// a comment or an answer, which every device opens.
#[tauri::command]
pub async fn hylla_draft_get(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::drafts::DraftTargetRequest,
) -> Result<Option<hylla_fe_api::drafts::KanbanDraft>, String> {
    hylla_fe_api::drafts::kanban_draft_get(state.work(), &request)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /draft_save`. The person's text is
/// never sized; a refusal is an answer, never an error.
#[tauri::command]
pub async fn hylla_draft_save(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::drafts::DraftSaveRequest,
) -> Result<hylla_fe_api::drafts::DraftSaveOutcome, String> {
    let limits = hylla_fe_api::WorkLimits::resolve(state.cascade()).map_err(|e| e.to_string())?;
    hylla_fe_api::drafts::kanban_draft_save(state.work(), &limits, request)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /draft_clear`.
#[tauri::command]
pub async fn hylla_draft_clear(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::drafts::DraftClearRequest,
) -> Result<hylla_fe_api::drafts::DraftClearOutcome, String> {
    hylla_fe_api::drafts::kanban_draft_clear(state.work(), &request)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /card_edit`, sized by this host's
/// declared work limits.
#[tauri::command]
pub async fn hylla_card_edit(
    state: State<'_, HyllaState>,
    registry: State<'_, crate::modules::workspace::WorkspaceRegistry>,
    request: CardEditRequest,
) -> Result<CardChangeOutcome, String> {
    card_edit_impl(&state, &registry, request).await
}

/// Tauri-free core of [`hylla_card_edit`]. Each file the new text links is
/// a path the caller names, the phone's included, so it must be inside a
/// folder open in Hylla before anything is read or written.
pub(crate) async fn card_edit_impl(
    state: &HyllaState,
    registry: &crate::modules::workspace::WorkspaceRegistry,
    request: CardEditRequest,
) -> Result<CardChangeOutcome, String> {
    crate::attachments::files_authorized(registry, &request.sent_paths()).map_err(|r| r.error)?;
    let limits = hylla_fe_api::WorkLimits::resolve(state.cascade()).map_err(|e| e.to_string())?;
    board_control::kanban_card_edit_with_locks(
        state.work(),
        state.settings(),
        Some(state.board_sessions()),
        &limits,
        request,
        board_person()?,
    )
    .await
    .map_err(|e| match e {
        // A refused link in the person's words: nothing was changed.
        hylla_fe_api::work_board::CardChangeError::Link(inner) => {
            hylla_fe_api::card_write::card_write_refusal(&inner).error
        }
        // A refused recipient, in the person's words, as a write says it.
        hylla_fe_api::work_board::CardChangeError::Recipients(inner) => {
            hylla_fe_api::card_write::recipient_refusal(&inner).error
        }
        other => other.to_string(),
    })
}

/// The Tauri leg of the devserver's `POST /card_style`.
#[tauri::command]
pub async fn hylla_card_style(
    state: State<'_, HyllaState>,
    request: CardStyleRequest,
) -> Result<CardChangeOutcome, String> {
    board_control::kanban_card_style(state.work(), state.settings(), request, board_person()?)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `GET /card_history`.
#[tauri::command]
pub async fn hylla_card_history(
    state: State<'_, HyllaState>,
    card_id: String,
) -> Result<Vec<KanbanCardVersion>, String> {
    board_control::kanban_card_history(state.work(), &card_id)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /board_column`.
#[tauri::command]
pub async fn hylla_board_column(
    state: State<'_, HyllaState>,
    request: BoardColumnRequest,
) -> Result<Vec<KanbanColumn>, String> {
    board_control::board_column_change(state.work(), state.settings(), request, board_person()?)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /board_archived_lane`.
#[tauri::command]
pub async fn hylla_board_archived_lane(
    state: State<'_, HyllaState>,
    request: ArchivedLaneRequest,
) -> Result<ArchivedLaneRequest, String> {
    board_control::board_archived_lane_set(state.settings(), request)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /card_reparent`: puts a card under
/// another card, or takes it out from under its parent.
#[tauri::command]
pub async fn hylla_card_reparent(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::CardReparentRequest,
) -> Result<CardChangeOutcome, String> {
    board_control::kanban_card_reparent(state.work(), state.settings(), request, board_person()?)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /board_sub_cards`.
#[tauri::command]
pub async fn hylla_board_sub_cards(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::SubCardsRequest,
) -> Result<hylla_fe_api::SubCardsRequest, String> {
    board_control::board_sub_cards_set(state.settings(), request)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /board_session_remove`.
#[tauri::command]
pub async fn hylla_board_session_remove(
    state: State<'_, HyllaState>,
    request: hylla_fe_api::BoardSessionRemoveRequest,
) -> Result<hylla_fe_api::BoardSessionRemoveRequest, String> {
    board_control::board_session_remove(state.settings(), state.board_sessions(), request)
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `GET /board_sessions`: how many days a
/// session stays in the recipient picker, or `null` when none is declared.
#[tauri::command]
pub async fn hylla_board_sessions_get(
    state: State<'_, HyllaState>,
) -> Result<Option<hylla_settings::BoardSessions>, String> {
    state
        .settings()
        .board_sessions()
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /board_sessions_set`; answers the
/// window as stored. A refused window writes nothing.
#[tauri::command]
pub async fn hylla_board_sessions_set(
    state: State<'_, HyllaState>,
    sessions: hylla_settings::BoardSessions,
) -> Result<hylla_settings::BoardSessions, String> {
    hylla_fe_api::board_control::board_sessions_set(state.settings(), &sessions)
        .await
        .map_err(|e| e.to_string())
}

/// The person's declaration does not enter the agent approval route.
#[tauri::command]
pub async fn hylla_board_delivery_settings_get(
    state: State<'_, HyllaState>,
) -> Result<Option<hylla_settings::BoardDeliverySettings>, String> {
    hylla_fe_api::board_delivery::board_delivery_settings(state.settings())
        .await
        .map_err(|error| error.to_string())
}

#[tauri::command]
pub async fn hylla_board_delivery_settings_set(
    state: State<'_, HyllaState>,
    settings: hylla_settings::BoardDeliverySettings,
) -> Result<hylla_settings::BoardDeliverySettings, String> {
    hylla_fe_api::board_delivery::board_delivery_settings_set(state.settings(), &settings)
        .await
        .map_err(|error| error.to_string())
}

/// The Tauri leg of the devserver's `POST /board_tag`.
#[tauri::command]
pub async fn hylla_board_tag(
    state: State<'_, HyllaState>,
    request: BoardTagRequest,
) -> Result<(), String> {
    board_control::board_tag_change(state.settings(), request)
        .await
        .map_err(|e| e.to_string())
}

// --- model settings ---------------------------------------------------------

/// One per-algo model setting on the wire (Em4c): routing `algo_id` + its
/// validated [`AlgoModelSetting`] payload. `updated_at` (Unix seconds) is
/// OUTPUT-only (stamped by `setting_set`); an inbound value is ignored. Storage
/// keying goes through the SHARED [`hylla_settings::model_setting_key`] /
/// [`strip_model_setting_prefix`] so the Tauri, MCP, and devserver surfaces name
/// ONE canonical `models.<algo_id>` row (S1 — never the old divergent
/// `model_settings.` namespace). `deny_unknown_fields`: a typo'd top-level wire
/// key fails loud instead of silently dropping (no silent caps, S4).
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelSettingWire {
    /// Canonical algo id (`summary`, `concepts`, …) — the `models.<algo_id>`
    /// keypath segment (fail-loud on non-canonical via [`AlgoModelSetting::validate`]).
    pub algo_id: String,
    /// The validated model-routing payload (model id, effort, caps, …).
    pub setting: AlgoModelSetting,
    /// Last-write time (Unix seconds), OUTPUT-only.
    #[serde(default)]
    pub updated_at: i64,
}

/// Off-Tauri core of [`hylla_model_settings_list`]: drains the flat settings KV,
/// keeps only `model_settings.*` rows, strips the prefix back to `algo_id`, and
/// deserializes each value. A row that fails to deserialize is a LOUD corrupt-row
/// error (fail-loud, names the key) — never silently skipped.
async fn model_settings_list_impl(settings: &SettingsDb) -> Result<Vec<ModelSettingWire>, String> {
    let listing = settings
        .setting_list(None)
        .await
        .map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    for entry in listing.items {
        let Some(algo_id) = strip_model_setting_prefix(&entry.key) else {
            continue;
        };
        let setting: AlgoModelSetting = serde_json::from_value(entry.value)
            .map_err(|e| format!("corrupt model setting {:?}: {e}", entry.key))?;
        out.push(ModelSettingWire {
            algo_id: algo_id.to_owned(),
            setting,
            updated_at: entry.updated_at.unix_timestamp(),
        });
    }
    Ok(out)
}

/// Lists every stored per-algo model setting for the FE model-settings screen
/// (fully drained — settings sets are small, no `limit` so no cap to report).
#[tauri::command]
pub async fn hylla_model_settings_list(
    state: State<'_, HyllaState>,
) -> Result<Vec<ModelSettingWire>, String> {
    model_settings_list_impl(state.settings()).await
}

/// Off-Tauri core of [`hylla_model_settings_upsert`]: validates the payload
/// against its `algo_id` BEFORE any write (fail-loud — an out-of-domain
/// `reasoning_effort`/`fallback_policy`, blank model, non-canonical `algo_id`,
/// or `<= 0` cap / negative margin errors here so NO row lands), then creates
/// atomically when `create_only` is true or preserves the legacy upsert
/// behavior otherwise.
async fn model_settings_upsert_impl(
    settings: &SettingsDb,
    wire: ModelSettingWire,
    create_only: bool,
) -> Result<(), String> {
    wire.setting
        .validate(&wire.algo_id)
        .map_err(|e| e.to_string())?;
    let value = serde_json::to_value(&wire.setting).map_err(|e| e.to_string())?;
    let key = model_setting_key(&wire.algo_id);
    if create_only {
        if settings
            .setting_create(&key, &value)
            .await
            .map_err(|e| e.to_string())?
        {
            Ok(())
        } else {
            Err(format!(
                "model setting for algo_id {:?} already exists",
                wire.algo_id
            ))
        }
    } else {
        settings
            .setting_set(&key, &value)
            .await
            .map_err(|e| e.to_string())
    }
}

/// Upserts a per-algo model setting (upsert on `algo_id`) by default. Passing
/// `create_only = Some(true)` requests an atomic create and fails loud if the
/// row already exists; omitted/`false` remains the backward-compatible upsert.
/// Validation runs before either write, so an invalid payload persists nothing.
#[tauri::command]
pub async fn hylla_model_settings_upsert(
    state: State<'_, HyllaState>,
    setting: ModelSettingWire,
    create_only: Option<bool>,
) -> Result<(), String> {
    model_settings_upsert_impl(state.settings(), setting, create_only.unwrap_or(false)).await
}

/// Off-Tauri core of [`hylla_model_settings_delete`]; `true` iff a row was removed.
async fn model_settings_delete_impl(settings: &SettingsDb, algo_id: &str) -> Result<bool, String> {
    settings
        .setting_delete(&model_setting_key(algo_id))
        .await
        .map_err(|e| e.to_string())
}

/// Deletes the model setting for `algo_id`; returns `true` if one was removed,
/// `false` if it was already absent.
#[tauri::command]
pub async fn hylla_model_settings_delete(
    state: State<'_, HyllaState>,
    algo_id: String,
) -> Result<bool, String> {
    model_settings_delete_impl(state.settings(), &algo_id).await
}

// --- concept link thresholds ------------------------------------------------

/// The Tauri leg of the devserver's `GET /concept_analogy_policy`: the
/// per-model concept-link thresholds and budget, or `null` when none is
/// declared (Hylla ships none).
#[tauri::command]
pub async fn hylla_concept_analogy_policy_get(
    state: State<'_, HyllaState>,
) -> Result<Option<hylla_config::ConceptAnalogyPolicy>, String> {
    state
        .settings()
        .concept_analogy_policy()
        .await
        .map_err(|e| e.to_string())
}

/// The Tauri leg of the devserver's `POST /concept_analogy_policy_set`: the
/// whole row, checked by the one reader every host uses, stored only while
/// the row is still `expected`, the one the writer read (`null` for none).
/// A refusal writes nothing and crosses as the devserver's body, so a row
/// changed since it was read carries `"changed_elsewhere": true`. The answer
/// is the policy as stored.
#[tauri::command]
pub async fn hylla_concept_analogy_policy_set(
    state: State<'_, HyllaState>,
    policy: serde_json::Value,
    expected: serde_json::Value,
) -> Result<hylla_config::ConceptAnalogyPolicy, serde_json::Value> {
    state
        .settings()
        .concept_analogy_policy_set(policy, expected)
        .await
        .map_err(|e| {
            let changed = matches!(
                e,
                hylla_settings::SettingsError::ConceptAnalogyPolicyChanged { .. }
            );
            let mut body = serde_json::json!({ "error": e.to_string() });
            if changed {
                body["changed_elsewhere"] = serde_json::Value::Bool(true);
            }
            body
        })
}

// --- provider endpoints -----------------------------------------------------

/// One provider endpoint on the wire: routing `provider_id` + its validated
/// [`hylla_config::ProviderSetting`]. The row and its rules live in
/// `hylla_settings` (`SettingsDb::provider_*`), so the Tauri and devserver
/// surfaces read and write ONE canonical `providers.<provider_id>` row.
///
/// SECRETS: `setting.key_env_var` is a variable NAME. `validate` screens it with
/// `EnvVarName::parse` before serialization, so a pasted VALUE is refused with
/// nothing persisted, and `deny_unknown_fields` refuses any field a caller
/// invents to carry one.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderSettingWire {
    /// Canonical provider id — the `providers.<provider_id>` keypath segment.
    pub provider_id: String,
    /// The validated endpoint payload (base url, auth mode, key NAME, bounds).
    pub setting: ProviderSetting,
    /// Last-write time (Unix seconds), OUTPUT-only.
    #[serde(default)]
    pub updated_at: i64,
    /// The core's screen of a stored row, OUTPUT-only and passed through.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fault: Option<ProviderRowFault>,
}

/// This command surface's words for a core provider-setting failure.
fn provider_setting_message(e: ProviderSettingError) -> String {
    match e {
        ProviderSettingError::Invalid(e) => e.to_string(),
        ProviderSettingError::Serialize(e) => e.to_string(),
        ProviderSettingError::AlreadyExists { provider_id } => {
            format!("provider setting for provider_id {provider_id:?} already exists")
        }
        ProviderSettingError::CorruptRow { key, source } => {
            format!("corrupt provider setting {key:?}: {source}")
        }
        ProviderSettingError::Settings(e) => e.to_string(),
    }
}

/// Off-Tauri core of [`hylla_provider_settings_list`]. A corrupt row is a loud
/// error naming the key, never skipped.
async fn provider_settings_list_impl(
    settings: &SettingsDb,
) -> Result<Vec<ProviderSettingWire>, String> {
    let entries = settings
        .provider_list()
        .await
        .map_err(provider_setting_message)?;
    Ok(entries
        .into_iter()
        .map(|entry| ProviderSettingWire {
            provider_id: entry.provider_id,
            setting: entry.setting,
            updated_at: entry.updated_at.unix_timestamp(),
            fault: entry.fault,
        })
        .collect())
}

/// Lists every declared provider endpoint (fully drained).
#[tauri::command]
pub async fn hylla_provider_settings_list(
    state: State<'_, HyllaState>,
) -> Result<Vec<ProviderSettingWire>, String> {
    provider_settings_list_impl(state.settings()).await
}

/// Off-Tauri core of [`hylla_provider_settings_upsert`]: validates BEFORE any
/// write, so a pasted key VALUE, a bad endpoint, an unsupported auth mode or a
/// non-positive bound persists nothing.
async fn provider_settings_upsert_impl(
    settings: &SettingsDb,
    wire: ProviderSettingWire,
    create_only: bool,
) -> Result<(), String> {
    settings
        .provider_set(&wire.provider_id, &wire.setting, create_only)
        .await
        .map_err(provider_setting_message)
}

/// Declares a provider endpoint (upsert on `provider_id`).
///
/// `create_only = Some(true)` requests an atomic create and fails loud on a
/// duplicate. A declared env VALUE is REFUSED, never stored: the refusal names
/// the provider and the rule that fired, never the offending text.
#[tauri::command]
pub async fn hylla_provider_settings_upsert(
    state: State<'_, HyllaState>,
    setting: ProviderSettingWire,
    create_only: Option<bool>,
) -> Result<(), String> {
    provider_settings_upsert_impl(state.settings(), setting, create_only.unwrap_or(false)).await
}

/// Off-Tauri core of [`hylla_provider_settings_delete`]; `true` iff removed.
async fn provider_settings_delete_impl(
    settings: &SettingsDb,
    provider_id: &str,
) -> Result<bool, String> {
    settings
        .provider_delete(provider_id)
        .await
        .map_err(|e| e.to_string())
}

/// Deletes the provider endpoint for `provider_id`; `true` if one was removed.
#[tauri::command]
pub async fn hylla_provider_settings_delete(
    state: State<'_, HyllaState>,
    provider_id: String,
) -> Result<bool, String> {
    provider_settings_delete_impl(state.settings(), &provider_id).await
}

// --- desktop layout ---------------------------------------------------------

/// The saved layout; `None` means the app's shipped default applies. A row
/// that is not a valid layout is an `Err`, never read as absent.
#[tauri::command]
pub async fn hylla_ui_layout_get(
    state: State<'_, HyllaState>,
) -> Result<Option<WorkbenchLayout>, String> {
    state
        .settings()
        .workbench()
        .await
        .map_err(|e| e.to_string())
}

/// Saves the layout whole; an invalid one is refused with nothing written.
#[tauri::command]
pub async fn hylla_ui_layout_set(
    state: State<'_, HyllaState>,
    layout: WorkbenchLayout,
) -> Result<(), String> {
    state
        .settings()
        .workbench_set(&layout)
        .await
        .map_err(|e| e.to_string())
}

/// Forgets the saved layout; `true` when there was one.
#[tauri::command]
pub async fn hylla_ui_layout_reset(state: State<'_, HyllaState>) -> Result<bool, String> {
    state
        .settings()
        .workbench_reset()
        .await
        .map_err(|e| e.to_string())
}

// --- workflow definitions ---------------------------------------------------

/// One `workflow_defs` row projected for a listing: identity and stamp only.
///
/// The DAG body is deliberately absent — a list screen renders names, and
/// shipping every body would hand the FE definitions that have not passed
/// [`WorkflowDefinition::load_stored`]'s gates. [`hylla_workflow_get`] is the gated
/// door to a body.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct WorkflowDefSummaryWire {
    /// Stable workflow id (`workflow_defs` primary key).
    pub id: String,
    /// Human-facing name.
    pub name: String,
    /// Definition-format schema version as STORED — a row at another version is
    /// listed rather than hidden, so an operator can see what must be replaced.
    pub schema_version: i64,
    /// Last-write time (Unix seconds).
    pub updated_at: i64,
}

/// [`WorkflowPersistError`] → an IPC message naming WHAT was wrong.
///
/// Branches on the typed variant (never a message substring): `Invalid` carries
/// one [`hylla_workflow::ValidationError`] per violation and its own `Display`
/// renders only a COUNT, which tells an author nothing about which node to fix.
fn render_persist_error(err: WorkflowPersistError) -> String {
    match err {
        WorkflowPersistError::Invalid(violations) => {
            let detail = violations
                .iter()
                .map(|v| format!("{:?} at {}: {}", v.code, v.path, v.message))
                .collect::<Vec<_>>()
                .join("; ");
            format!(
                "workflow definition failed validation ({} violations): {detail}",
                violations.len()
            )
        }
        other => other.to_string(),
    }
}

/// Off-Tauri core of [`hylla_workflow_upsert`]: typed-deserialize then
/// [`WorkflowDefinition::persist`], which runs static `validate()` and the
/// schema-version gate BEFORE any row is written.
///
/// Deserialization is its own step so an unparseable body is named as a shape
/// error rather than reaching the DAG gates at all.
async fn workflow_upsert_impl(
    settings: &SettingsDb,
    definition: serde_json::Value,
) -> Result<(), String> {
    let def: WorkflowDefinition = serde_json::from_value(definition)
        .map_err(|e| format!("workflow definition is not a valid DAG document: {e}"))?;
    def.persist(settings).await.map_err(render_persist_error)
}

/// Declares a workflow definition (upsert on its `id`).
///
/// A definition that fails static validation or carries a foreign
/// `schema_version` is REFUSED with the violating codes and paths, and NOTHING
/// is written — the engine never sees a definition it cannot run.
#[tauri::command]
pub async fn hylla_workflow_upsert(
    state: State<'_, HyllaState>,
    definition: serde_json::Value,
) -> Result<(), String> {
    workflow_upsert_impl(state.settings(), definition).await
}

/// Off-Tauri core of [`hylla_workflow_list`]: every declared definition, fully
/// drained (definition sets are small — no `limit`, so no cap to report).
async fn workflow_list_impl(settings: &SettingsDb) -> Result<Vec<WorkflowDefSummaryWire>, String> {
    let listing = settings
        .workflow_list(None)
        .await
        .map_err(|e| e.to_string())?;
    Ok(listing
        .items
        .into_iter()
        .map(|row| WorkflowDefSummaryWire {
            id: row.id,
            name: row.name,
            schema_version: row.schema_version,
            updated_at: row.updated_at.unix_timestamp(),
        })
        .collect())
}

/// Lists every declared workflow definition ordered by id (fully drained).
#[tauri::command]
pub async fn hylla_workflow_list(
    state: State<'_, HyllaState>,
) -> Result<Vec<WorkflowDefSummaryWire>, String> {
    workflow_list_impl(state.settings()).await
}

/// Off-Tauri core of [`hylla_workflow_get`]: reads through
/// [`WorkflowDefinition::load_stored`] — the same call a run resolves with — so a
/// declaration naming a stored composite reads back as the graph that WOULD run,
/// and a stored body that no longer parses, resolves, agrees with its envelope,
/// or validates is surfaced LOUD instead of handed back. The body returned is the
/// RESOLVED definition. Miss = `Ok(None)`.
async fn workflow_get_impl(
    settings: &SettingsDb,
    id: &str,
) -> Result<Option<serde_json::Value>, String> {
    let Some(def) = WorkflowDefinition::load_stored(settings, id)
        .await
        .map_err(render_persist_error)?
    else {
        return Ok(None);
    };
    serde_json::to_value(&def)
        .map(Some)
        .map_err(|e| e.to_string())
}

/// Fetches one declared workflow definition by id; a miss is `null`, never a
/// substituted default. A stored definition that fails the read gates is a
/// typed IPC error.
#[tauri::command]
pub async fn hylla_workflow_get(
    state: State<'_, HyllaState>,
    id: String,
) -> Result<Option<serde_json::Value>, String> {
    workflow_get_impl(state.settings(), &id).await
}

// --- agent routes -----------------------------------------------------------

/// One `agent_routes` row on the wire: the declared `agent_type` binding.
///
/// `upstream_env_names` carries variable NAMES only. There is deliberately NO
/// env-VALUE field: values live in the environment and are read at spawn time
/// (the secrets rule), and [`SettingsDb::routes_set`] refuses a non-NAME element
/// ahead of serialization.
#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AgentRouteWire {
    /// Declaration key a spawn resolves by.
    pub agent_type: String,
    /// Harness kind label, kept verbatim (no compiled vocabulary).
    pub kind: String,
    /// `harness_profiles.name` this route spawns through (live foreign key).
    pub profile_name: String,
    /// Model id handed to the harness.
    pub model: String,
    /// Name of the lagom ceiling sealed at spawn.
    pub base_policy_ref: String,
    /// `argv[0]` of the upstream command.
    pub upstream_command: String,
    /// Upstream arguments, stored as declared. Crosses IPC as a JSON array and
    /// is never joined/shell-split — a round trip would tear any element
    /// containing a space. Required, as every declared column below: the write
    /// replaces the row, so a default would silently strip what is stored.
    pub upstream_args: Vec<String>,
    /// NAMES of the environment variables the upstream command needs.
    pub upstream_env_names: Vec<String>,
    /// Name of the builtin-tool deny set. Required key, nullable value: `null`
    /// is no declaration, and an omitted key is refused rather than read as one.
    #[serde(deserialize_with = "Option::deserialize")]
    pub deny_set_ref: Option<String>,
    /// Reasoning effort the harness is launched at. Required key, nullable value: `null`
    /// declares none, and an omitted key is refused so a write cannot drop a stored one.
    #[serde(deserialize_with = "Option::deserialize")]
    pub effort: Option<String>,
    /// Last-write time (Unix seconds), OUTPUT-only (restamped on write).
    #[serde(default)]
    pub updated_at: i64,
}

/// Projects a stored [`AgentRouteRow`] to its wire form. The wire names a
/// profile on every route, so a stored route with none is refused rather
/// than given a name nobody declared; no write stores such a route today.
fn to_wire_route(r: AgentRouteRow) -> Result<AgentRouteWire, hylla_settings::SettingsError> {
    let profile_name = r.profile()?.to_owned();
    Ok(AgentRouteWire {
        agent_type: r.agent_type,
        kind: r.kind,
        profile_name,
        model: r.model,
        base_policy_ref: r.base_policy_ref,
        upstream_command: r.upstream_command,
        upstream_args: r.upstream_args,
        upstream_env_names: r.upstream_env_names,
        deny_set_ref: r.deny_set_ref,
        effort: r.effort,
        updated_at: r.updated_at.unix_timestamp(),
    })
}

/// Wire → [`AgentRouteRow`]. `updated_at` is copied from `donor` (the
/// un-nameable `OffsetDateTime`, same workaround as the harness wire) and is
/// overwritten by `routes_set`'s restamp before it reaches storage.
fn from_wire_route(wire: AgentRouteWire, donor: &HarnessProfile) -> AgentRouteRow {
    AgentRouteRow {
        agent_type: wire.agent_type,
        kind: wire.kind,
        profile_name: Some(wire.profile_name),
        model: wire.model,
        base_policy_ref: wire.base_policy_ref,
        upstream_command: wire.upstream_command,
        upstream_args: wire.upstream_args,
        upstream_env_names: wire.upstream_env_names,
        updated_at: donor.updated_at,
        deny_set_ref: wire.deny_set_ref,
        effort: wire.effort,
        max_turns: None,
    }
}

/// Off-Tauri core of [`hylla_routes_set`]. The env-NAME screen and the key
/// screen both live in [`SettingsDb::routes_set`]; this path adds none of its
/// own, so the IPC door and the devserver door cannot decide the same
/// declaration differently.
async fn routes_set_impl(
    settings: &SettingsDb,
    donor: &HarnessProfile,
    wire: AgentRouteWire,
) -> Result<(), String> {
    settings
        .routes_set(&from_wire_route(wire, donor))
        .await
        .map_err(|e| e.to_string())
}

/// Declares an agent route (upsert on `agent_type`).
///
/// An `upstream_env_names` element that is not a canonical variable NAME is
/// REFUSED before serialization, so a pasted secret VALUE never reaches disk;
/// the refusal names the column and position, never the offending element.
#[tauri::command]
pub async fn hylla_routes_set(
    state: State<'_, HyllaState>,
    route: AgentRouteWire,
) -> Result<(), String> {
    routes_set_impl(state.settings(), state.harness_ts_donor(), route).await
}

/// Off-Tauri core of [`hylla_routes_list`]: every route, fully drained.
async fn routes_list_impl(settings: &SettingsDb) -> Result<Vec<AgentRouteWire>, String> {
    let listing = settings
        .routes_list(None)
        .await
        .map_err(|e| e.to_string())?;
    listing
        .items
        .into_iter()
        .map(|r| to_wire_route(r).map_err(|e| e.to_string()))
        .collect()
}

/// Lists every declared agent route ordered by `agent_type` (fully drained).
#[tauri::command]
pub async fn hylla_routes_list(
    state: State<'_, HyllaState>,
) -> Result<Vec<AgentRouteWire>, String> {
    routes_list_impl(state.settings()).await
}

// --- shipped defaults --------------------------------------------------------

/// Off-Tauri core of [`hylla_shipped_differences`].
async fn shipped_differences_impl(
    settings: &SettingsDb,
) -> Result<Vec<hylla_settings::ShippedDifference>, String> {
    hylla_workflow::shipped_differences(settings)
        .await
        .map_err(|e| e.to_string())
}

/// Every seeded row that holds something other than what this release ships: the user's
/// value and the new default, side by side.
#[tauri::command]
pub async fn hylla_shipped_differences(
    state: State<'_, HyllaState>,
) -> Result<Vec<hylla_settings::ShippedDifference>, String> {
    shipped_differences_impl(state.settings()).await
}

/// Off-Tauri core of [`hylla_shipped_reset`].
async fn shipped_reset_impl(settings: &SettingsDb, id: &str) -> Result<(), String> {
    hylla_workflow::reset_to_shipped(settings, id)
        .await
        .map_err(|e| e.to_string())
}

/// Puts the shipped default back into the row `id` (`<set>/<key>`), recording it so the next
/// release moves it again.
#[tauri::command]
pub async fn hylla_shipped_reset(state: State<'_, HyllaState>, id: String) -> Result<(), String> {
    shipped_reset_impl(state.settings(), &id).await
}

// --- enrichment claim policy -------------------------------------------------

/// The enrichment claim policy on the wire: how long a claim holds, and
/// whether a caller other than the holder may submit a held node.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClaimPolicyWire {
    /// Lease length in milliseconds; must be greater than zero.
    pub lease_ms: u64,
    /// Whether another caller may submit a node someone else holds.
    pub foreign_submit: bool,
}

/// Off-Tauri core of [`hylla_enrichment_claim_policy_get`]. `None` means no
/// policy is declared, so every claim refuses until one is.
async fn claim_policy_get_impl(settings: &SettingsDb) -> Result<Option<ClaimPolicyWire>, String> {
    Ok(settings
        .enrichment_claim_policy()
        .await
        .map_err(|e| e.to_string())?
        .map(|p| ClaimPolicyWire {
            lease_ms: p.lease_ms.get(),
            foreign_submit: p.foreign_submit,
        }))
}

/// Off-Tauri core of [`hylla_enrichment_claim_policy_set`]: a zero lease is
/// refused before any write; the answer is the row read back.
async fn claim_policy_set_impl(
    settings: &SettingsDb,
    policy: ClaimPolicyWire,
) -> Result<ClaimPolicyWire, String> {
    let lease_ms = std::num::NonZeroU64::new(policy.lease_ms)
        .ok_or_else(|| "lease_ms must be greater than zero".to_owned())?;
    settings
        .enrichment_claim_policy_set(&EnrichmentClaimPolicy {
            lease_ms,
            foreign_submit: policy.foreign_submit,
        })
        .await
        .map_err(|e| e.to_string())?;
    claim_policy_get_impl(settings)
        .await?
        .ok_or_else(|| "the claim policy is absent after a successful write".to_owned())
}

/// Reads the declared enrichment claim policy; `None` when undeclared.
#[tauri::command]
pub async fn hylla_enrichment_claim_policy_get(
    state: State<'_, HyllaState>,
) -> Result<Option<ClaimPolicyWire>, String> {
    claim_policy_get_impl(state.settings()).await
}

/// Declares the enrichment claim policy, replacing any earlier one.
#[tauri::command]
pub async fn hylla_enrichment_claim_policy_set(
    state: State<'_, HyllaState>,
    policy: ClaimPolicyWire,
) -> Result<ClaimPolicyWire, String> {
    claim_policy_set_impl(state.settings(), policy).await
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn db() -> SettingsDb {
        SettingsDb::open_in_memory().await.expect("open settings")
    }

    /// The desktop's review lists a kept language-server edit with both sides, and its reset
    /// takes the shipped row back; a row nothing ships is refused by name.
    #[tokio::test]
    async fn shipped_review_and_reset_through_the_command_cores() {
        let db = db().await;
        hylla_workflow::seed_shipped_defaults(&db)
            .await
            .expect("seed");
        db.seed_default_ingest_declarations().await.expect("seed");
        assert!(shipped_differences_impl(&db)
            .await
            .expect("review")
            .is_empty());

        db.lsp_set(&hylla_settings::LspServer {
            language: "rust".into(),
            command: "rust-analyzer".into(),
            args: vec![],
            root_markers: Some(vec!["Cargo.toml".into(), "Cargo.lock".into()]),
            install_hint: None,
        })
        .await
        .expect("edit");
        let review = shipped_differences_impl(&db).await.expect("review");
        let ids: Vec<&str> = review.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(ids, ["lsp_servers/rust"]);

        shipped_reset_impl(&db, "lsp_servers/rust")
            .await
            .expect("reset");
        assert!(shipped_differences_impl(&db)
            .await
            .expect("review")
            .is_empty());
        let err = shipped_reset_impl(&db, "lsp_servers/zig")
            .await
            .expect_err("nothing ships for zig");
        assert_eq!(
            err,
            "`lsp_servers/zig` has no shipped default to reset to; \
             `hylla settings review` lists settings you can reset"
        );
    }

    /// The row the claim path reads is the one the command wrote, and a zero
    /// lease leaves the prior declaration in place.
    #[tokio::test]
    async fn claim_policy_round_trips_and_a_zero_lease_is_refused() {
        let db = db().await;
        assert_eq!(claim_policy_get_impl(&db).await, Ok(None));

        let declared = ClaimPolicyWire {
            lease_ms: 45_000,
            foreign_submit: false,
        };
        assert_eq!(claim_policy_set_impl(&db, declared).await, Ok(declared));
        let stored = db
            .enrichment_claim_policy()
            .await
            .expect("read")
            .expect("declared");
        assert_eq!(
            (stored.lease_ms.get(), stored.foreign_submit),
            (45_000, false)
        );

        let refused = claim_policy_set_impl(
            &db,
            ClaimPolicyWire {
                lease_ms: 0,
                foreign_submit: true,
            },
        )
        .await
        .expect_err("a zero lease holds nothing");
        assert!(refused.contains("lease_ms"), "{refused}");
        assert_eq!(claim_policy_get_impl(&db).await, Ok(Some(declared)));
    }

    /// Seeds defaults and returns a donor profile supplying the un-nameable
    /// `OffsetDateTime` for wire→profile construction (mirrors the app's
    /// startup capture).
    async fn seeded_with_donor(db: &SettingsDb) -> HarnessProfile {
        db.seed_default_harness_profiles().await.expect("seed");
        db.harness_list(Some(1))
            .await
            .expect("list")
            .items
            .into_iter()
            .next()
            .expect("a seeded donor row")
    }

    /// Seeds an EMPTY `env`: the settings crate refuses to persist env VALUES
    /// (secrets stay spawn-time-only), so any seeded value would fail the
    /// preflight before the assertion under test is reached.
    fn sample_wire(name: &str, timeout_ms: u64) -> HarnessProfileWire {
        let env = BTreeMap::new();
        HarnessProfileWire {
            name: name.into(),
            // "b c" holds an embedded space: any join/split round trip would
            // tear it into two elements — see `argv_survives_verbatim`.
            argv: vec!["x".into(), "a".into(), "b c".into(), "--flag=1".into()],
            env,
            env_names: vec!["PATH".into(), "HOME".into()],
            cwd: None,
            config_dir: "cfg".into(),
            mcp_seed: Some(serde_json::json!({ "mcpServers": {} })),
            output_mode: "jsonl".into(),
            timeout_ms,
            api_auth_mode: "api_key".into(),
            api_key_env_var: Some("MY_KEY_NAME".into()),
            api_base_url: Some("https://example.test/v1".into()),
            updated_at: 0,
        }
    }

    /// An IPC payload omitting `env_names` is refused at deserialization, never
    /// read as "none": the upsert replaces the row, so a default would silently
    /// strip the stored pass-through and fail the next spawn.
    #[test]
    fn a_wire_without_env_names_is_refused() {
        let mut value = serde_json::to_value(sample_wire("omit", 1000)).expect("to json");
        serde_json::from_value::<HarnessProfileWire>(value.clone()).expect("control parses");
        value
            .as_object_mut()
            .expect("object")
            .remove("env_names")
            .expect("wire carries env_names");
        let err = serde_json::from_value::<HarnessProfileWire>(value)
            .expect_err("an omitted env_names must refuse");
        assert!(err.to_string().contains("env_names"), "{err}");
    }

    /// `argv` crosses wire→profile→wire as a LIST, element-for-element. Locks
    /// the D2-β defect out: joining to a string and re-splitting would turn the
    /// space-bearing `"b c"` into two elements (4, not 3).
    #[tokio::test]
    async fn argv_survives_verbatim_no_join_split() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;
        let wire = HarnessProfileWire {
            argv: vec!["claude".into(), "-p".into(), "two words".into()],
            ..sample_wire("verbatim", 1000)
        };
        let back = to_wire_profile(from_wire_profile(wire, &donor).expect("wire→profile"));
        assert_eq!(back.argv, vec!["claude", "-p", "two words"]);
        assert_eq!(back.argv.len(), 3, "3 elements, never re-split into 4");
    }

    /// Acceptance (1): harness CRUD round-trips through the wire — upsert then
    /// list preserves argv/env/config exactly; delete removes it.
    #[tokio::test]
    async fn harness_crud_roundtrip_through_wire() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;

        harness_upsert_impl(&db, &donor, sample_wire("mine", 90_000))
            .await
            .expect("upsert");

        let listed = harness_list_impl(&db).await.expect("list");
        let got = listed
            .iter()
            .find(|p| p.name == "mine")
            .expect("upserted row present");
        assert_eq!(got.argv, vec!["x", "a", "b c", "--flag=1"]);
        assert!(got.env.is_empty(), "no env values persisted: {:?}", got.env);
        assert_eq!(
            got.env_names,
            vec!["PATH", "HOME"],
            "passed NAMES round-trip"
        );
        assert_eq!(got.config_dir, "cfg");
        assert_eq!(got.output_mode, "jsonl");
        assert_eq!(got.api_auth_mode, "api_key");
        assert_eq!(got.api_key_env_var.as_deref(), Some("MY_KEY_NAME"));
        assert_eq!(got.timeout_ms, 90_000);
        assert!(got.updated_at > 0, "upsert restamped updated_at");

        assert!(
            harness_delete_impl(&db, "mine").await.expect("delete"),
            "delete removed the row"
        );
        assert!(
            !harness_list_impl(&db)
                .await
                .expect("list")
                .iter()
                .any(|p| p.name == "mine"),
            "deleted row gone"
        );
        // Deleting an absent name reports false, never errors.
        assert!(!harness_delete_impl(&db, "mine").await.expect("re-delete"));
    }

    /// Env VALUES are rejected at the wire boundary, zero-mutation, and the
    /// error names the offending VAR but never echoes its secret value —
    /// otherwise the fail-loud message would itself leak what it guards.
    #[tokio::test]
    async fn env_value_rejected_names_var_never_value_no_write() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;

        let mut wire = sample_wire("leaky", 1000);
        wire.env.insert("MY_SECRET".into(), "s3cr3t-value".into());

        let err = harness_upsert_impl(&db, &donor, wire)
            .await
            .expect_err("env value rejected");
        assert!(err.contains("MY_SECRET"), "names offending var: {err}");
        assert!(
            !err.to_string().contains("s3cr3t-value"),
            "never echoes the value: {err}"
        );
        assert!(
            !harness_list_impl(&db)
                .await
                .expect("list")
                .iter()
                .any(|p| p.name == "leaky"),
            "zero-mutation: no row landed"
        );
    }

    /// Acceptance (1): the three seeded defaults are visible through the list
    /// command (claude / codex / omp).
    #[tokio::test]
    async fn seeded_defaults_visible_through_list() {
        let db = db().await;
        db.seed_default_harness_profiles().await.expect("seed");
        let listed = harness_list_impl(&db).await.expect("list");
        let names: Vec<&str> = listed.iter().map(|p| p.name.as_str()).collect();
        for want in ["claude", "codex", "omp"] {
            assert!(names.contains(&want), "seeded {want:?} visible: {names:?}");
        }
    }

    /// Zero `timeout_ms` is rejected before any write (fail-loud, delegated to
    /// the crate); nothing lands.
    #[tokio::test]
    async fn zero_timeout_rejected_no_write() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;
        assert!(
            harness_upsert_impl(&db, &donor, sample_wire("z", 0))
                .await
                .is_err(),
            "zero timeout rejected"
        );
        assert!(
            !harness_list_impl(&db)
                .await
                .expect("list")
                .iter()
                .any(|p| p.name == "z"),
            "no zero-timeout row leaked"
        );
    }

    /// The credential-less auth mode a local endpoint declares survives
    /// wire→db→wire; its token must stay the one `hylla-settings` persists, or
    /// the desktop and the stored row disagree with no compile error.
    #[tokio::test]
    async fn auth_mode_none_roundtrips_through_wire() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;

        let wire = HarnessProfileWire {
            api_auth_mode: "none".into(),
            api_key_env_var: None,
            ..sample_wire("ollama", 1000)
        };
        assert_eq!(
            from_wire_profile(wire.clone(), &donor)
                .expect("wire→profile")
                .api_auth_mode,
            ApiAuthMode::None
        );

        harness_upsert_impl(&db, &donor, wire)
            .await
            .expect("upsert");
        let listed = harness_list_impl(&db).await.expect("list");
        let got = listed
            .iter()
            .find(|p| p.name == "ollama")
            .expect("upserted row present");
        assert_eq!(got.api_auth_mode, "none");
        assert_eq!(got.api_key_env_var, None);
    }

    /// Unknown enum wire tokens (output_mode / api_auth_mode) fail loud and
    /// never reach the db.
    #[tokio::test]
    async fn unknown_enum_tokens_fail_loud() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;

        let mut bad_mode = sample_wire("bm", 1000);
        bad_mode.output_mode = "yaml".into();
        assert!(harness_upsert_impl(&db, &donor, bad_mode).await.is_err());

        let mut bad_auth = sample_wire("ba", 1000);
        bad_auth.api_auth_mode = "oauth2".into();
        assert!(harness_upsert_impl(&db, &donor, bad_auth).await.is_err());

        assert!(
            !harness_list_impl(&db)
                .await
                .expect("list")
                .iter()
                .any(|p| p.name == "bm" || p.name == "ba"),
            "no bad-token row leaked"
        );
    }

    /// Every token the settings crate writes reads back to the same variant through the wire, and
    /// an unknown one is refused as the caller's input, naming the field and what it accepts.
    #[test]
    fn every_stored_token_reads_back_and_an_unknown_one_names_its_field() {
        for mode in [OutputMode::Json, OutputMode::Jsonl, OutputMode::Text] {
            assert_eq!(parse_output_mode(mode.as_str()), Ok(mode));
        }
        for mode in [
            ApiAuthMode::Subscription,
            ApiAuthMode::ApiKey,
            ApiAuthMode::None,
        ] {
            assert_eq!(parse_auth_mode(mode.as_str()), Ok(mode));
        }
        assert_eq!(
            parse_output_mode("yaml"),
            Err("unknown output_mode \"yaml\" (expected \"json\", \"jsonl\", or \"text\")".into())
        );
        assert_eq!(
            parse_auth_mode("oauth2"),
            Err(
                "unknown api_auth_mode \"oauth2\" (expected \"subscription\", \"api_key\", or \"none\")"
                    .into()
            )
        );
    }

    /// Acceptance (2), compile-time proof: destructuring EVERY field of
    /// [`HarnessProfileWire`] without `..` — a future secret-VALUE field
    /// (`api_key`, `api_secret`, …) would fail to compile, forcing review. The
    /// sole credential-shaped field holds a NAME, never a value.
    #[test]
    fn wire_has_no_secret_value_field() {
        let HarnessProfileWire {
            name: _,
            argv: _,
            env: _,
            env_names: _,
            cwd: _,
            config_dir: _,
            mcp_seed: _,
            output_mode: _,
            timeout_ms: _,
            api_auth_mode: _,
            api_key_env_var,
            api_base_url: _,
            updated_at: _,
        } = sample_wire("k", 1);
        assert_eq!(api_key_env_var.as_deref(), Some("MY_KEY_NAME"));
    }

    /// Acceptance (1): prompt CRUD round-trips — upsert/get/list/delete over the
    /// wire; a miss is a typed fail-loud error (NO generic fallback).
    #[tokio::test]
    async fn prompt_crud_roundtrip_and_miss_fails_loud() {
        let db = db().await;
        // `default` is the shipped component, standing beneath the rows with
        // none of its own here; `math-books` is the user's, created first.
        let default = wire_group("default").expect("shipped component");
        let math = wire_group("math-books").expect("user group");
        prompt_upsert_impl(&db, &math, "function", "summarize", "M0")
            .await
            .expect_err("a body for a component that does not exist is refused");
        db.group_create(&math).await.expect("create the user group");

        prompt_upsert_impl(&db, &default, "function", "summarize", "T1")
            .await
            .expect("upsert");
        let got = prompt_get_impl(&db, &default, "function", "summarize")
            .await
            .expect("get");
        assert_eq!(got.template, "T1");
        assert_eq!(got.prompt_group, default.as_str());
        assert!(got.updated_at > 0);

        // Overwrite same key.
        prompt_upsert_impl(&db, &default, "function", "summarize", "T2")
            .await
            .expect("overwrite");
        assert_eq!(
            prompt_get_impl(&db, &default, "function", "summarize")
                .await
                .expect("get")
                .template,
            "T2"
        );

        // A DIFFERENT action is a miss → typed fail-loud error, no fallback.
        let err = prompt_get_impl(&db, &default, "function", "translate")
            .await
            .expect_err("miss must error");
        assert!(
            err.contains("translate"),
            "error names the missing key: {err}"
        );

        // The group is a REAL axis on this surface: same (node_type, action) in
        // a second group is a second row, projected with its own group, and a
        // scoped list/delete never reaches across.
        prompt_upsert_impl(&db, &math, "function", "summarize", "M1")
            .await
            .expect("user-group upsert");
        assert_eq!(
            prompt_get_impl(&db, &math, "function", "summarize")
                .await
                .expect("get")
                .prompt_group,
            math.as_str()
        );
        assert_eq!(
            prompt_list_impl(&db, Some(&math))
                .await
                .expect("list")
                .len(),
            1,
            "a scoped list sees only its own group"
        );
        assert_eq!(prompt_list_impl(&db, None).await.expect("list").len(), 2);
        assert!(prompt_delete_impl(&db, &math, "function", "summarize")
            .await
            .expect("scoped delete"));

        assert_eq!(prompt_list_impl(&db, None).await.expect("list").len(), 1);
        assert!(prompt_delete_impl(&db, &default, "function", "summarize")
            .await
            .expect("delete"));
        assert!(prompt_list_impl(&db, None).await.expect("list").is_empty());
        assert!(
            !prompt_delete_impl(&db, &default, "function", "summarize")
                .await
                .expect("re-delete"),
            "deleting an absent template reports false"
        );
    }

    /// A minimal valid setting payload (model id only).
    fn model_setting(model: &str) -> AlgoModelSetting {
        AlgoModelSetting {
            model: model.into(),
            reasoning_effort: None,
            max_input_tokens: None,
            max_batch_tokens: None,
            max_batch_items: None,
            max_batch_bytes: None,
            embedding_dim: None,
            request_dimensions: None,
            tokenizer: None,
            fallback_policy: None,
            margin: None,
        }
    }

    /// Acceptance (Em4c): model-setting CRUD round-trips through the wire —
    /// upsert/list/delete; an invalid payload fails loud BEFORE the write so no
    /// row leaks; the list prefix-strip recovers `algo_id` exactly.
    #[tokio::test]
    async fn model_settings_crud_and_validation_no_leak() {
        let db = db().await;

        let mut s = model_setting("openrouter/z-ai/glm-5.3-flash");
        s.reasoning_effort = Some("low".into());
        model_settings_upsert_impl(
            &db,
            ModelSettingWire {
                algo_id: "summary".into(),
                setting: s,
                updated_at: 0,
            },
            false,
        )
        .await
        .expect("upsert");

        let listed = model_settings_list_impl(&db).await.expect("list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].algo_id, "summary");
        assert_eq!(listed[0].setting.model, "openrouter/z-ai/glm-5.3-flash");
        assert_eq!(listed[0].setting.reasoning_effort.as_deref(), Some("low"));
        assert!(listed[0].updated_at > 0, "upsert stamped updated_at");

        // Invalid fallback_policy → loud error, nothing persisted.
        let mut bad = model_setting("m");
        bad.fallback_policy = Some("nope".into());
        assert!(
            model_settings_upsert_impl(
                &db,
                ModelSettingWire {
                    algo_id: "embed".into(),
                    setting: bad,
                    updated_at: 0,
                },
                false,
            )
            .await
            .is_err(),
            "invalid fallback_policy rejected"
        );
        assert_eq!(
            model_settings_list_impl(&db).await.expect("list2").len(),
            1,
            "invalid setting never persisted"
        );

        // Non-canonical algo_id (uppercase) fails loud too.
        assert!(
            model_settings_upsert_impl(
                &db,
                ModelSettingWire {
                    algo_id: "Summary".into(),
                    setting: model_setting("m"),
                    updated_at: 0,
                },
                false,
            )
            .await
            .is_err(),
            "non-canonical algo_id rejected"
        );

        assert!(model_settings_delete_impl(&db, "summary")
            .await
            .expect("del"));
        assert!(
            !model_settings_delete_impl(&db, "summary")
                .await
                .expect("re-del"),
            "deleting an absent setting reports false"
        );
        assert!(model_settings_list_impl(&db)
            .await
            .expect("list3")
            .is_empty());
    }

    /// Em4 create-only parity: first create wins; a duplicate is a loud
    /// conflict and preserves the entire stored row; the legacy upsert path
    /// can subsequently edit it. Validation still precedes both write modes.
    #[tokio::test]
    async fn model_settings_atomic_create_conflict_then_upsert() {
        let db = db().await;
        let key = model_setting_key("summary");

        model_settings_upsert_impl(
            &db,
            ModelSettingWire {
                algo_id: "summary".into(),
                setting: model_setting("openai/original"),
                updated_at: 0,
            },
            true,
        )
        .await
        .expect("atomic create");
        let original = db
            .setting_get(&key)
            .await
            .expect("read original")
            .expect("created row");

        let conflict = model_settings_upsert_impl(
            &db,
            ModelSettingWire {
                algo_id: "summary".into(),
                setting: model_setting("openai/challenger"),
                updated_at: 0,
            },
            true,
        )
        .await
        .expect_err("duplicate create must conflict");
        assert!(conflict.contains("already exists"), "{conflict}");
        assert_eq!(
            db.setting_get(&key)
                .await
                .expect("read after conflict")
                .expect("row remains"),
            original,
            "duplicate create changed stored bytes or timestamp"
        );

        model_settings_upsert_impl(
            &db,
            ModelSettingWire {
                algo_id: "summary".into(),
                setting: model_setting("openai/edited"),
                updated_at: 0,
            },
            false,
        )
        .await
        .expect("legacy upsert");
        let edited = db
            .setting_get(&key)
            .await
            .expect("read edited")
            .expect("row remains");
        assert_ne!(edited.value, original.value, "upsert did not edit bytes");

        let mut invalid = model_setting("openai/invalid");
        invalid.fallback_policy = Some("not-a-policy".into());
        assert!(model_settings_upsert_impl(
            &db,
            ModelSettingWire {
                algo_id: "embed".into(),
                setting: invalid,
                updated_at: 0,
            },
            true,
        )
        .await
        .is_err());
        assert!(
            db.setting_get(&model_setting_key("embed"))
                .await
                .expect("read invalid target")
                .is_none(),
            "invalid create wrote a row"
        );
    }

    /// S4: a typo'd top-level wire key is a LOUD deserialize error, never
    /// silently dropped. `deny_unknown_fields` on [`ModelSettingWire`].
    #[test]
    fn unknown_wire_field_is_a_loud_deserialize_error() {
        let err = serde_json::from_value::<ModelSettingWire>(serde_json::json!({
            "algo_id": "summary",
            "setting": { "model": "m" },
            "updatd_at": 5
        }))
        .expect_err("typo field must fail loud");
        assert!(
            err.to_string().contains("unknown field"),
            "deny_unknown_fields must reject `updatd_at`: {err}"
        );
    }

    /// S1: the shared builder mints the canonical `models.<algo>` key — proving
    /// the Tauri surface no longer uses the divergent `model_settings.` prefix.
    #[test]
    fn model_setting_key_is_canonical_models_prefix() {
        assert_eq!(model_setting_key("summary"), "models.summary");
    }

    /// Seeds one workflow event row. Mirrors the devserver test's `ev` helper so
    /// the two legs assert over identical fixtures (transport parity).
    fn ev(id: &str, run: &str, name: &str, payload: serde_json::Value) -> EventRow {
        EventRow {
            id: id.into(),
            ts_ms: 1,
            scope: "step".into(),
            run_id: Some(run.into()),
            workflow: Some("wf".into()),
            step_key: Some("root/a".into()),
            name: name.into(),
            payload,
            caused_by: None,
        }
    }

    /// Acceptance (3): append→query returns id-ordered items; `run_id` filter
    /// isolates one run; `limit` clips + reports `truncated` loud — semantics
    /// byte-identical to the K1 devserver leg (`workflow_events_replay_filter_and_truncation`).
    #[tokio::test]
    async fn workflow_events_replay_filter_and_truncation() {
        let db = db().await;
        // 3 rows across 2 runs, appended out of id order to prove ordering is by id.
        db.event_append(&ev(
            "0190-c",
            "r2",
            "step_started",
            serde_json::json!({"k": 3}),
        ))
        .await
        .expect("append c");
        db.event_append(&ev(
            "0190-a",
            "r1",
            "step_started",
            serde_json::json!({"k": 1}),
        ))
        .await
        .expect("append a");
        db.event_append(&ev(
            "0190-b",
            "r1",
            "step_completed",
            serde_json::json!({"k": 2}),
        ))
        .await
        .expect("append b");

        // Full replay ("0"): id-ordered, all three.
        let all = workflow_events_impl(&db, Some("0"), None, None)
            .await
            .expect("replay");
        assert!(!all.truncated, "unlimited drain never truncates");
        let ids: Vec<&str> = all.items.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(ids, ["0190-a", "0190-b", "0190-c"], "ordered by id");

        // `run_id` filter isolates r1's two rows only.
        let r1 = workflow_events_impl(&db, Some("0"), Some("r1"), None)
            .await
            .expect("run filter");
        let r1_ids: Vec<&str> = r1.items.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(r1_ids, ["0190-a", "0190-b"], "run filter isolates r1");

        // `after` cursor: strictly-later rows only (no off-by-one at the cursor id).
        let after_a = workflow_events_impl(&db, Some("0190-a"), None, None)
            .await
            .expect("after cursor");
        let after_ids: Vec<&str> = after_a.items.iter().map(|e| e.id.as_str()).collect();
        assert_eq!(after_ids, ["0190-b", "0190-c"], "after excludes cursor row");

        // `limit=1` clips AND reports truncated (no silent cap).
        let clipped = workflow_events_impl(&db, Some("0"), None, Some(1))
            .await
            .expect("limit");
        assert_eq!(clipped.items.len(), 1);
        assert!(clipped.truncated, "limit clipped → truncated flag loud");
    }

    /// Acceptance (3): `payload` survives the Tauri leg as a first-class JSON
    /// value, never a double-encoded string — the same falsifier target the K1
    /// devserver leg locks (`workflow_event_payload_is_not_double_encoded`).
    #[tokio::test]
    async fn workflow_events_payload_is_not_double_encoded() {
        let db = db().await;
        db.event_append(&ev(
            "0190-a",
            "r1",
            "step_completed",
            serde_json::json!({"nested": {"n": 1}, "arr": [true, null]}),
        ))
        .await
        .expect("append");

        let page = workflow_events_impl(&db, Some("0"), None, None)
            .await
            .expect("query");
        let v = serde_json::to_value(&page.items[0]).expect("to_value");
        assert!(
            v["payload"].is_object(),
            "payload must be a JSON object, got {:?}",
            v["payload"]
        );
        assert_eq!(v["payload"]["nested"]["n"], serde_json::json!(1));
    }

    // --- declaration doors --------------------------------------------------

    /// A single-agent definition at the current schema version, `id`/`name`
    /// distinct so a read-back that crossed the two is visible.
    fn declaration(id: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "name": format!("name-of-{id}"),
            "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
            "graph": {
                "nodes": [
                    { "kind": "agent", "id": "a", "agent_type": "enrichment",
                      "prompt": { "group": "g", "node_type": "enrichment", "action": "summarize" },
                      "inputs": {} }
                ],
                "edges": []
            }
        })
    }

    /// The declaration gate, both directions in one observable: a VALID
    /// definition declared through the command reads back through the gated read
    /// path, and an INVALID one (two nodes sharing id `a`) is refused with its
    /// violating code and stores NOTHING.
    ///
    /// The valid arm is the positive control: a gate that refused everything
    /// would fail here, so "refused" alone cannot pass this test.
    #[tokio::test]
    async fn a_declared_workflow_reads_back_and_an_invalid_one_is_refused() {
        let db = db().await;

        workflow_upsert_impl(&db, declaration("wf-good"))
            .await
            .expect("a valid declaration must persist");
        let read = workflow_get_impl(&db, "wf-good")
            .await
            .expect("read")
            .expect("the declared definition must be present");
        assert_eq!(
            read,
            declaration("wf-good"),
            "the definition did not survive the declaration round trip"
        );

        let mut invalid = declaration("wf-bad");
        let nodes = invalid["graph"]["nodes"]
            .as_array_mut()
            .expect("nodes array");
        nodes.push(nodes[0].clone());

        let refusal = workflow_upsert_impl(&db, invalid)
            .await
            .expect_err("a duplicate-id definition must be refused");
        assert!(
            refusal.contains("DuplicateId"),
            "the refusal must name what was wrong, got {refusal:?}"
        );
        assert!(
            workflow_get_impl(&db, "wf-bad")
                .await
                .expect("read")
                .is_none(),
            "a refused definition must leave no row for the engine to trip over"
        );

        let listed = workflow_list_impl(&db).await.expect("list");
        let ids: Vec<&str> = listed.iter().map(|w| w.id.as_str()).collect();
        assert_eq!(
            ids,
            vec!["wf-good"],
            "only the accepted declaration may be listed"
        );
        assert_eq!(listed[0].name, "name-of-wf-good");
    }

    /// A declaration referencing the shipped `judge` composite, as MCP stores it
    /// verbatim: an agent step feeding a composite reference.
    fn composite_declaration(id: &str, composite: &str) -> serde_json::Value {
        serde_json::json!({
            "id": id,
            "name": format!("name-of-{id}"),
            "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
            "graph": {
                "nodes": [
                    { "kind": "agent", "id": "draft", "agent_type": "enrichment",
                      "prompt": { "group": "g", "node_type": "enrichment", "action": "summarize" },
                      "inputs": {} },
                    { "kind": "composite", "id": "judge", "composite": composite,
                      "inputs": { "candidates": { "step": "draft", "field": null } } }
                ],
                "edges": [ { "from": "draft", "to": "judge" } ]
            }
        })
    }

    /// A stored declaration naming the seeded `judge` reads back through the
    /// command as the resolved graph a run would execute, and one naming an
    /// undeclared composite is refused naming it — the negative arm keeps a read
    /// path that accepted anything from passing.
    #[tokio::test]
    async fn a_stored_judge_declaration_reads_back_resolved() {
        let db = db().await;
        hylla_workflow::seed_shipped_defaults(&db)
            .await
            .expect("seed as the host does at startup");
        let schema = hylla_workflow::DEFINITION_SCHEMA_VERSION;
        db.workflow_upsert(
            "wf-judge",
            "name-of-wf-judge",
            schema,
            &composite_declaration("wf-judge", "judge"),
        )
        .await
        .expect("verbatim store");
        db.workflow_upsert(
            "wf-ghost",
            "name-of-wf-ghost",
            schema,
            &composite_declaration("wf-ghost", "no-such-composite"),
        )
        .await
        .expect("verbatim store");

        let read = workflow_get_impl(&db, "wf-judge")
            .await
            .expect("a judge declaration must read back")
            .expect("present");
        assert_eq!(read["id"], "wf-judge");
        let judge = read["graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|n| n["id"] == "judge")
            .unwrap_or_else(|| panic!("judge step missing: {read}"));
        assert_eq!(judge["kind"], "parallel", "{read}");
        assert!(
            judge.to_string().contains(r#""agent_type":"judge""#),
            "the judge body must be resolved in: {read}"
        );

        let refusal = workflow_get_impl(&db, "wf-ghost")
            .await
            .expect_err("an undeclared composite must be refused");
        assert!(refusal.contains("no-such-composite"), "got {refusal:?}");
    }

    /// THE ORACLE for THIS host's composite resolution source: a declaration
    /// naming a composite NOBODY COMPILED reads back through the command as the
    /// resolved graph a run would execute, and DELETING the row turns the same
    /// read into a refusal naming it.
    ///
    /// `triage-never-shipped` is not a shipped asset, so the accept arm cannot
    /// pass against the shipped set; and an EMPTY library refuses both arms, so it
    /// cannot pass either.
    #[tokio::test]
    async fn a_stored_composite_reads_back_resolved_and_a_deletion_is_refused() {
        const WF: &str = "wf-tauri-composite-2d78";
        const COMPOSITE: &str = "triage-never-shipped-2d78";

        let db = db().await;
        db.composite_upsert(
            COMPOSITE,
            &serde_json::json!({
                "name": COMPOSITE,
                "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
                "body": {
                    "nodes": [ { "kind": "agent", "id": "score", "agent_type": "triager",
                                 "prompt": { "group": "g", "node_type": "triager",
                                             "action": "score" },
                                 "inputs": { "candidates": { "step": "candidates",
                                                             "field": null } } } ],
                    "edges": []
                }
            }),
        )
        .await
        .expect("store the composite");
        db.workflow_upsert(
            WF,
            WF,
            hylla_workflow::DEFINITION_SCHEMA_VERSION,
            &serde_json::json!({
                "id": WF,
                "name": WF,
                "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
                "graph": {
                    "nodes": [
                        { "kind": "agent", "id": "draft", "agent_type": "enrichment",
                          "prompt": { "group": "g", "node_type": "enrichment",
                                      "action": "summarize" },
                          "inputs": {} },
                        { "kind": "composite", "id": "review", "composite": COMPOSITE,
                          "inputs": { "candidates": { "step": "draft", "field": null } } }
                    ],
                    "edges": [ { "from": "draft", "to": "review" } ]
                }
            }),
        )
        .await
        .expect("store the declaration verbatim");

        let read = workflow_get_impl(&db, WF)
            .await
            .expect("a stored composite must resolve")
            .expect("present");
        let review = read["graph"]["nodes"]
            .as_array()
            .expect("nodes")
            .iter()
            .find(|n| n["id"] == "review")
            .unwrap_or_else(|| panic!("review step missing: {read}"));
        assert_eq!(
            review["kind"], "parallel",
            "the composite was handed back unresolved: {read}"
        );
        assert!(
            review.to_string().contains(r#""agent_type":"triager""#),
            "the stored body must be resolved in: {read}"
        );

        assert!(db.composite_delete(COMPOSITE).await.expect("delete"));
        let refusal = workflow_get_impl(&db, WF)
            .await
            .expect_err("a deleted composite must refuse the read");
        assert!(refusal.contains(COMPOSITE), "got {refusal:?}");
    }

    /// A body that is not a DAG document at all is named as a shape error before
    /// it can reach the DAG gates, and stores nothing.
    #[tokio::test]
    async fn a_non_dag_body_is_refused_as_a_shape_error() {
        let db = db().await;
        let err = workflow_upsert_impl(&db, serde_json::json!({ "junk": 1 }))
            .await
            .expect_err("a non-DAG body must be refused");
        assert!(err.contains("not a valid DAG document"), "got {err:?}");
        assert!(workflow_list_impl(&db).await.expect("list").is_empty());
    }

    /// A route whose every column carries a distinct value, so a read-back that
    /// crossed two fields is visible rather than masked by shared content.
    fn route_wire(agent_type: &str) -> AgentRouteWire {
        AgentRouteWire {
            agent_type: agent_type.into(),
            kind: "claude-code".into(),
            profile_name: "claude".into(),
            model: "opus".into(),
            base_policy_ref: "researcher".into(),
            upstream_command: "claude".into(),
            // "b c" holds an embedded space: a join/split round trip would tear it.
            upstream_args: vec!["-p".into(), "b c".into()],
            // Synthetic NAME; no real credential appears here.
            upstream_env_names: vec!["SYNTHETIC_TOKEN_NAME".into()],
            deny_set_ref: Some("claude-default".into()),
            effort: Some("low".into()),
            updated_at: 0,
        }
    }

    /// A declared route reads back column-for-column, and `updated_at` is the
    /// repo's stamp rather than the caller's — the write door owns the clock.
    #[tokio::test]
    async fn a_declared_route_reads_back_every_column() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;

        routes_set_impl(&db, &donor, route_wire("enricher"))
            .await
            .expect("a valid route must persist");

        let listed = routes_list_impl(&db).await.expect("list");
        assert_eq!(listed.len(), 1, "exactly the declared route");
        let got = &listed[0];
        assert_eq!(got.agent_type, "enricher");
        assert_eq!(got.kind, "claude-code");
        assert_eq!(got.profile_name, "claude");
        assert_eq!(got.model, "opus");
        assert_eq!(got.base_policy_ref, "researcher");
        assert_eq!(got.upstream_command, "claude");
        assert_eq!(got.upstream_args, vec!["-p".to_owned(), "b c".to_owned()]);
        assert_eq!(
            got.upstream_env_names,
            vec!["SYNTHETIC_TOKEN_NAME".to_owned()]
        );
        assert_eq!(got.deny_set_ref.as_deref(), Some("claude-default"));
        assert_eq!(got.effort.as_deref(), Some("low"));
        assert!(
            got.updated_at > 0,
            "the repo must restamp, not carry the caller's 0"
        );
    }

    /// An env element that is a VALUE rather than a NAME is refused before
    /// serialization: no row lands, and the refusal never renders the element —
    /// it may BE the secret the screen exists to catch.
    #[tokio::test]
    async fn a_route_env_value_is_refused_and_never_echoed() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;

        // Name-illegal characters, so nothing here can be read as a variable NAME.
        let pasted = "sk-synthetic/NOT+A+NAME=";
        let mut wire = route_wire("enricher");
        wire.upstream_env_names = vec![pasted.into()];

        let refusal = routes_set_impl(&db, &donor, wire)
            .await
            .expect_err("an env VALUE must be refused");
        assert!(
            !refusal.contains(pasted),
            "the refusal echoed the offending element: {refusal:?}"
        );
        assert!(
            refusal.contains("upstream_env_names"),
            "the refusal must name the column, got {refusal:?}"
        );
        assert!(
            routes_list_impl(&db).await.expect("list").is_empty(),
            "a refused declaration must leave no row"
        );
    }

    /// A blank or whitespace effort is refused at the IPC write, naming the column, and no row
    /// lands.
    #[tokio::test]
    async fn a_blank_or_whitespace_route_effort_is_refused() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;
        for bad in ["", " ", "lo w"] {
            let mut wire = route_wire("enricher");
            wire.effort = Some(bad.into());
            let refusal = routes_set_impl(&db, &donor, wire)
                .await
                .expect_err("a malformed effort must be refused");
            assert!(
                refusal.contains("agent_routes.effort"),
                "{bad:?}: {refusal}"
            );
            assert!(
                routes_list_impl(&db).await.expect("list").is_empty(),
                "{bad:?} left a row"
            );
        }
    }

    /// An IPC route payload omitting any declared column is refused at
    /// deserialization, never read as "none": the set replaces the row, so a
    /// default would silently strip what is stored.
    #[test]
    fn a_route_wire_omitting_a_declared_column_is_refused() {
        let value = serde_json::to_value(route_wire("omit")).expect("to json");
        serde_json::from_value::<AgentRouteWire>(value.clone()).expect("control parses");
        for field in [
            "upstream_args",
            "upstream_env_names",
            "deny_set_ref",
            "effort",
        ] {
            let mut omitted = value.clone();
            omitted
                .as_object_mut()
                .expect("object")
                .remove(field)
                .unwrap_or_else(|| panic!("wire carries {field}"));
            let err = serde_json::from_value::<AgentRouteWire>(omitted)
                .expect_err("an omitted declared column must refuse");
            assert!(err.to_string().contains(field), "{field}: {err}");
        }
        let mut null_deny = value;
        null_deny["deny_set_ref"] = serde_json::Value::Null;
        let parsed =
            serde_json::from_value::<AgentRouteWire>(null_deny).expect("null is a declaration");
        assert_eq!(parsed.deny_set_ref, None);
    }

    /// Re-sending a listed route keeps every declared column: an edit must
    /// never wipe one the wire failed to carry.
    #[tokio::test]
    async fn re_sending_a_listed_route_keeps_every_declared_column() {
        let db = db().await;
        let donor = seeded_with_donor(&db).await;
        routes_set_impl(&db, &donor, route_wire("enricher"))
            .await
            .expect("seed");
        let before = db.routes_get("enricher").await.expect("get").expect("row");
        let listed = routes_list_impl(&db).await.expect("list").remove(0);
        routes_set_impl(&db, &donor, listed).await.expect("re-send");
        let after = db.routes_get("enricher").await.expect("get").expect("row");
        assert_eq!(after.upstream_args, before.upstream_args);
        assert_eq!(after.upstream_env_names, before.upstream_env_names);
        assert_eq!(after.deny_set_ref, before.deny_set_ref);
        assert!(before.deny_set_ref.is_some(), "precondition: declared");
        assert_eq!(after.effort, before.effort);
        assert!(before.effort.is_some(), "precondition: declared");
    }

    /// An embedding model declared before launch, reached with no key, so
    /// turning it on needs no network: declaring resolves the model and makes
    /// the board's vector index, and embeds nothing.
    const BOARD_MODEL: &str = "[models.embed_board]\nmodel = \"local/nomic-embed-text\"\nembedding_dim = 8\nmax_input_tokens = 8192\ntokenizer = \"cl100k_base\"\n\n[providers.local]\nbase_url = \"http://127.0.0.1:9/v1\"\nauth_mode = \"none\"\ntimeout_ms = 1000\nconnect_timeout_ms = 500\n";

    /// The app turns meaning search on and off through its own commands, over
    /// Tauri's IPC as the Settings window calls them: a refusal names its
    /// field or model and writes nothing, and once on, the board search
    /// offers meaning.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn board_search_setting_turns_meaning_on_over_ipc_and_a_refusal_writes_nothing() {
        use tauri::Manager as _;

        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![
                hylla_board_search_settings_get,
                hylla_board_search_settings_set,
                hylla_board_search,
            ])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("the mock app builds");
        let (state, _storage) = crate::hylla::test_state_declaring(root.path(), BOARD_MODEL).await;
        app.manage(state);
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("the main window");
        let call = |cmd: &str, body: serde_json::Value| {
            tauri::test::get_ipc_response(
                &window,
                tauri::webview::InvokeRequest {
                    cmd: cmd.to_owned(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "tauri://localhost".parse().expect("the app origin"),
                    body: tauri::ipc::InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_owned(),
                },
            )
            .map(|r| r.deserialize::<serde_json::Value>().expect("a json answer"))
        };
        let read = || call("hylla_board_search_settings_get", serde_json::json!({}));
        let set = |settings: serde_json::Value| {
            call(
                "hylla_board_search_settings_set",
                serde_json::json!({ "settings": settings }),
            )
        };
        let modes = || {
            call(
                "hylla_board_search",
                serde_json::json!({ "request": { "limit": 1 } }),
            )
            .map(|a| a["modes"].clone())
        };

        let shipped = serde_json::to_value(hylla_settings::shipped_board_search().expect("seed"))
            .expect("json");
        assert_eq!(read(), Ok(shipped.clone()), "the seed, off");
        assert_eq!(modes(), Ok(serde_json::json!(["keyword"])));

        let on = |model: Option<&str>| {
            let mut s = serde_json::json!({
                "embeddings": true,
                "similarity_threshold": 0.3,
                "keyword_weight": 1.0,
                "vector_weight": 1.0,
                "search_deadline_ms": 10000,
            });
            if let Some(m) = model {
                s["embedding_model"] = serde_json::json!(m);
            }
            s
        };
        // Each refusal reaches the webview as its words with its kind and
        // field beside them, which the screen says in the person's words.
        let unnamed = set(on(None)).expect_err("on with no model");
        assert_eq!(unnamed["refusal"], "setting", "{unnamed}");
        assert_eq!(unnamed["field"], "embedding_model", "{unnamed}");
        assert!(
            unnamed["error"]
                .as_str()
                .is_some_and(|e| e.contains("embedding_model")),
            "{unnamed}"
        );
        let undeclared = set(on(Some("embed_nowhere"))).expect_err("an undeclared model");
        assert_eq!(undeclared["refusal"], "model", "{undeclared}");
        assert!(
            undeclared["error"]
                .as_str()
                .is_some_and(|e| e.contains("embed_nowhere")),
            "{undeclared}"
        );
        let mut far = on(Some("embed_board"));
        far["similarity_threshold"] = serde_json::json!(2.0);
        let out_of_range = set(far).expect_err("a threshold no cosine reaches");
        assert_eq!(out_of_range["refusal"], "setting", "{out_of_range}");
        assert_eq!(
            out_of_range["field"], "similarity_threshold",
            "{out_of_range}"
        );
        assert_eq!(read(), Ok(shipped.clone()), "nothing written");
        assert_eq!(modes(), Ok(serde_json::json!(["keyword"])));

        let stored = set(on(Some("embed_board"))).expect("on with a declared model");
        assert_eq!(stored, on(Some("embed_board")));
        assert_eq!(read(), Ok(on(Some("embed_board"))));
        assert_eq!(
            modes(),
            Ok(serde_json::json!(["keyword", "vector", "mixed"]))
        );

        // Off again keeps the model and threshold, so on needs no second answer.
        let mut off = on(Some("embed_board"));
        off["embeddings"] = serde_json::json!(false);
        assert_eq!(set(off.clone()), Ok(off));
        assert_eq!(modes(), Ok(serde_json::json!(["keyword"])));
        // A board still asking by meaning is told it is off, by kind.
        let refused = call(
            "hylla_board_search",
            serde_json::json!({ "request": { "query": "heron", "mode": "vector" } }),
        )
        .expect_err("meaning is off");
        assert_eq!(refused["refusal"], "embeddings_off", "{refused}");
        assert!(
            refused["error"]
                .as_str()
                .is_some_and(|e| e.contains("board.search")),
            "{refused}"
        );
    }

    /// Saving the setting is no search: when the app cannot write its
    /// `work.db` while turning meaning on, the Settings window is sent the
    /// host's own words as `other`, never a search that could not finish, and
    /// nothing is saved.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn turning_meaning_on_with_work_db_unwritable_keeps_the_settings_own_refusal_over_ipc() {
        use tauri::Manager as _;

        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![
                hylla_board_search_settings_get,
                hylla_board_search_settings_set,
            ])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("the mock app builds");
        let (state, _storage) = crate::hylla::test_state_declaring(root.path(), BOARD_MODEL).await;
        app.manage(state);
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("the main window");
        let call = |cmd: &str, body: serde_json::Value| {
            tauri::test::get_ipc_response(
                &window,
                tauri::webview::InvokeRequest {
                    cmd: cmd.to_owned(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "tauri://localhost".parse().expect("the app origin"),
                    body: tauri::ipc::InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_owned(),
                },
            )
            .map(|r| r.deserialize::<serde_json::Value>().expect("a json answer"))
        };
        let work_db =
            hylla_config::resolve_data_dirs(&crate::hylla::test_cascade(root.path()), None)
                .expect("resolve")
                .work_db()
                .path
                .into_std_path_buf();
        let read_only = |on: bool| {
            let mut perms = std::fs::metadata(&work_db).expect("work.db").permissions();
            perms.set_readonly(on);
            std::fs::set_permissions(&work_db, perms).expect("set work.db's permissions");
        };
        let shipped = serde_json::to_value(hylla_settings::shipped_board_search().expect("seed"))
            .expect("json");

        read_only(true);
        let refused = call(
            "hylla_board_search_settings_set",
            serde_json::json!({ "settings": {
                "embeddings": true,
                "embedding_model": "embed_board",
                "similarity_threshold": 0.3,
                "keyword_weight": 1.0,
                "vector_weight": 1.0,
                "search_deadline_ms": 10000,
            } }),
        );
        read_only(false);
        let refused = refused.expect_err("work.db cannot be written");
        let words = refused["error"].as_str().unwrap_or_default();
        assert!(words.contains("readonly"), "{refused}");
        assert_eq!(
            refused,
            serde_json::json!({ "error": words, "refusal": "other" }),
            "the setting's own refusal, with no search failure's cause"
        );
        assert_eq!(
            call("hylla_board_search_settings_get", serde_json::json!({})),
            Ok(shipped),
            "a refused save writes nothing"
        );
    }

    /// Over Tauri's IPC, as the Settings window and the picker call them: the
    /// picker's window reads and changes, a window of no days is refused
    /// with the old one kept, and a session is taken off the board only once
    /// it is no longer connected; while it is, the refusal says so and the
    /// session stays.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn delivery_policy_over_ipc_validates_and_preserves_refused_row() {
        use tauri::Manager as _;
        let root = tempfile::tempdir().expect("root");
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![
                hylla_board_delivery_settings_get,
                hylla_board_delivery_settings_set,
            ])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("app");
        let (state, _storage) = crate::hylla::test_state(root.path()).await;
        state
            .settings()
            .seed_default_board_delivery()
            .await
            .expect("seed");
        app.manage(state);
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("window");
        let call = |cmd: &str, body: serde_json::Value| {
            tauri::test::get_ipc_response(
                &window,
                tauri::webview::InvokeRequest {
                    cmd: cmd.to_owned(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "tauri://localhost".parse().expect("origin"),
                    body: tauri::ipc::InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_owned(),
                },
            )
            .map(|response| response.deserialize::<serde_json::Value>().expect("json"))
        };
        let value = serde_json::json!({"skip_states":["waiting"],"skip_columns":["done"]});
        assert_eq!(
            call(
                "hylla_board_delivery_settings_set",
                serde_json::json!({"settings":value})
            ),
            Ok(value.clone())
        );
        assert!(call(
            "hylla_board_delivery_settings_set",
            serde_json::json!({"settings":{"skip_states":[],"skip_columns":["missing-column"]}})
        )
        .is_err());
        assert_eq!(
            call("hylla_board_delivery_settings_get", serde_json::json!({})),
            Ok(value)
        );
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn board_sessions_over_ipc_hold_the_window_and_keep_a_connected_session() {
        use tauri::Manager as _;

        let root = tempfile::tempdir().expect("tempdir");
        let app = tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![
                hylla_board_sessions_get,
                hylla_board_sessions_set,
                hylla_board_session_remove,
            ])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("the mock app builds");
        let (state, _storage) = crate::hylla::test_state(root.path()).await;
        let sessions = state.board_sessions().to_path_buf();
        let settings = state.settings().clone();
        settings
            .board_identity_bind("planner", "u-planner")
            .await
            .expect("bind");
        app.manage(state);
        let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
            .build()
            .expect("the main window");
        let call = |cmd: &str, body: serde_json::Value| {
            tauri::test::get_ipc_response(
                &window,
                tauri::webview::InvokeRequest {
                    cmd: cmd.to_owned(),
                    callback: tauri::ipc::CallbackFn(0),
                    error: tauri::ipc::CallbackFn(1),
                    url: "tauri://localhost".parse().expect("the app origin"),
                    body: tauri::ipc::InvokeBody::Json(body),
                    headers: Default::default(),
                    invoke_key: tauri::test::INVOKE_KEY.to_owned(),
                },
            )
            .map(|r| r.deserialize::<serde_json::Value>().expect("a json answer"))
        };
        let read = || call("hylla_board_sessions_get", serde_json::json!({}));
        let set = |days: u32| {
            call(
                "hylla_board_sessions_set",
                serde_json::json!({ "sessions": { "shown_days": days } }),
            )
        };
        let remove = || {
            call(
                "hylla_board_session_remove",
                serde_json::json!({ "request": { "name": "planner" } }),
            )
        };

        let shipped = serde_json::to_value(hylla_settings::shipped_board_sessions().expect("seed"))
            .expect("json");
        assert_eq!(read(), Ok(shipped), "the seed");
        assert_eq!(set(3), Ok(serde_json::json!({ "shown_days": 3 })));
        let refused = set(0).expect_err("no days");
        assert!(
            refused.as_str().is_some_and(|e| e.contains("shown_days")),
            "{refused}"
        );
        assert_eq!(read(), Ok(serde_json::json!({ "shown_days": 3 })));

        let live = hylla_settings::claim_board_name(&sessions, "planner").expect("live");
        let refused = remove().expect_err("connected");
        assert!(
            refused
                .as_str()
                .is_some_and(|e| e.contains("planner is connected now")),
            "{refused}"
        );
        assert!(settings
            .board_identity("planner")
            .await
            .expect("read")
            .is_some());
        drop(live);
        assert_eq!(remove(), Ok(serde_json::json!({ "name": "planner" })));
        assert_eq!(
            settings.board_identity("planner").await.expect("read"),
            None
        );
    }

    /// The deep card writes, by name: each runs in a stand-in process of its own.
    ///
    /// - `nested_move`: a person moves a card with a card under it into "Waiting on you"; it
    ///   moves alone, right after the queue read.
    /// - `enter_running`: a person moves a ticket into the queue's declared column, and the
    ///   free card under it enters with it, in the same write.
    /// - `finish_done`: a session moves its own card into a releasing column, which finishes
    ///   its duty and frees the duty that waited on it. Only a session's move speaks for a
    ///   session, so this one calls the board's move that the MCP server's tool calls, on a
    ///   thread with a worker's stack; the tool handler's own frames above it are not counted.
    /// - `done_over_ipc`: a person moves that same card into the releasing column, which stops
    ///   the session's duty and frees the one waiting on it.
    /// - `edit_links`: a person edits a card's title and text with a link to another card.
    /// - `answer`: a person answers a question on a board card.
    /// - `approve`: a person approves an agent's settings request. The case waits for the
    ///   catch-up the decision starts, a task of the app's runtime that writes the decision's
    ///   answer onto the board, so that task runs on a worker's stack too.
    /// - `deny`: a person denies one, with words, and the case waits for its catch-up too.
    /// - `archive`: a person takes a card off the board.
    /// - `restore`: a person brings an archived card back.
    /// - `create_link`: a person makes a card whose text links to another card.
    /// - `comment_link`: a person comments with a link to another card.
    const STACK_CASES: [&str; 12] = [
        "nested_move",
        "enter_running",
        "finish_done",
        "done_over_ipc",
        "edit_links",
        "answer",
        "approve",
        "deny",
        "archive",
        "restore",
        "create_link",
        "comment_link",
    ];

    /// The writes the phone sends, each by the name of the case above it repeats: the stand-in
    /// sends the same request through the arm a phone's call reaches on the desktop, on a worker
    /// of the app's runtime. The phone's link is served on Unix only.
    #[cfg(unix)]
    const PHONE_STACK_CASES: [&str; 7] = [
        "phone_edit_links",
        "phone_answer",
        "phone_approve",
        "phone_archive",
        "phone_restore",
        "phone_create_link",
        "phone_comment_link",
    ];
    #[cfg(not(unix))]
    const PHONE_STACK_CASES: [&str; 0] = [];

    /// The case a stand-in runs.
    const STACK_CASE_ENV: &str = "HYLLA_TEST_STACK_CASE";
    /// The folder the parent made for a stand-in's stores, so it goes however the child ends.
    const STACK_ROOT_ENV: &str = "HYLLA_TEST_STACK_ROOT";
    /// The stack, in bytes, of each thread of the runtime the stand-in's write runs on.
    const STACK_BYTES_ENV: &str = "HYLLA_TEST_STACK_BYTES";

    /// The stack each worker of the app's runtime gets: tokio's default.
    const WORKER_STACK: usize = 2 * 1024 * 1024;
    /// The stack each case must fit. A write that needs more than half a worker's stack is the
    /// one whose large future is boxed at its boundary, so a case that grows past it fails here
    /// while the app still runs.
    const HALF_STACK: usize = WORKER_STACK / 2;
    /// The stack a stand-in seeds its stores on, so seeding never decides a case.
    const SEED_STACK: usize = 8 * 1024 * 1024;

    /// What Rust's stack guard writes to stderr before it aborts on an overflow.
    const OVERFLOWED: &str = "has overflowed its stack";

    /// The line a stand-in prints, with its case, once its write has landed, so a run that
    /// matched no test cannot pass.
    const LANDED: &str = "stack case landed:";

    /// How long one stand-in may run. One takes a few seconds; a hung one is killed at this
    /// deadline, since the app's test profile ends no test on its own.
    const STAND_IN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(90);

    /// Each deep card write a person, a phone or a session makes fits half the stack of a
    /// worker of the app's own runtime in this build. Each case runs in a process of its own,
    /// since a stack overflow aborts the whole process. A case that overflows half the stack
    /// runs once more on a whole worker's stack, so the failure says whether the app itself
    /// still fits.
    #[test]
    fn each_deep_card_write_fits_a_worker_stack() {
        for case in STACK_CASES.into_iter().chain(PHONE_STACK_CASES) {
            let half = run_stand_in(case, HALF_STACK);
            if half.landed(case) {
                continue;
            }
            assert!(
                half.stderr.contains(OVERFLOWED),
                "{case}: the write did not finish: {half}"
            );
            let whole = run_stand_in(case, WORKER_STACK);
            let verdict = if whole.landed(case) {
                "it needs more than half a worker's stack: find the new large future (an awaited \
                 future held in a caller's frame) and box it at its boundary"
            } else {
                "it overflows a whole worker's stack: the app's own write fails"
            };
            panic!("{case}: {verdict}\non half the stack: {half}\non the whole: {whole}");
        }
    }

    /// What one stand-in did.
    struct StandInRun {
        status: std::process::ExitStatus,
        timed_out: bool,
        stdout: String,
        stderr: String,
    }

    impl StandInRun {
        fn landed(&self, case: &str) -> bool {
            !self.timed_out
                && self.status.success()
                // At a line's end: a libtest that runs one test at a time prints the test's
                // name with no line break before the test's own output.
                && self
                    .stdout
                    .lines()
                    .any(|l| l.ends_with(&format!("{LANDED} {case}")))
        }
    }

    impl std::fmt::Display for StandInRun {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let killed = if self.timed_out {
                " (killed at the deadline)"
            } else {
                ""
            };
            write!(
                f,
                "{:?}{killed}\n{}\n{}",
                self.status, self.stdout, self.stderr
            )
        }
    }

    /// Runs the stand-in for `case` in a process of its own, every thread of its runtime
    /// `stack` bytes, and waits for it until [`STAND_IN_DEADLINE`], when it is killed. The
    /// child is reaped and its folder removed on every path.
    fn run_stand_in(case: &str, stack: usize) -> StandInRun {
        use std::io::Read as _;

        let name = module_path!()
            .split_once("::")
            .map(|(_, rest)| format!("{rest}::stack_case_stand_in"))
            .expect("a crate-qualified module path");
        let root = tempfile::tempdir().expect("tempdir");
        let mut command = std::process::Command::new(std::env::current_exe().expect("this binary"));
        command
            .args([name.as_str(), "--exact", "--ignored", "--nocapture"])
            .env(STACK_CASE_ENV, case)
            .env(STACK_ROOT_ENV, root.path())
            .env(STACK_BYTES_ENV, stack.to_string())
            // The stack the stand-in's runtime is given, not one a runner's setting widened.
            .env_remove("RUST_MIN_STACK")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::piped())
            .stderr(std::process::Stdio::piped());
        let mut child = command.spawn().expect("the stand-in starts");
        let pipes: [Box<dyn std::io::Read + Send>; 2] = [
            Box::new(child.stdout.take().expect("piped stdout")),
            Box::new(child.stderr.take().expect("piped stderr")),
        ];
        // Each pipe is read to its end on a thread of its own, so a full pipe never stalls
        // the child, and its end is the sign the child is gone.
        let (sent, ends) = std::sync::mpsc::channel();
        for (which, mut pipe) in pipes.into_iter().enumerate() {
            let sent = sent.clone();
            std::thread::spawn(move || {
                let mut said = Vec::new();
                let _ = pipe.read_to_end(&mut said);
                let _ = sent.send((which, said));
            });
        }
        drop(sent);
        let deadline = std::time::Instant::now() + STAND_IN_DEADLINE;
        let mut said = [Vec::new(), Vec::new()];
        let mut timed_out = false;
        for _ in 0..said.len() {
            match ends.recv_timeout(deadline.saturating_duration_since(std::time::Instant::now())) {
                Ok((which, bytes)) => said[which] = bytes,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                    timed_out = true;
                    break;
                }
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        if timed_out {
            // Not yet reaped, so the handle still names this test's own child.
            let _ = child.kill();
        }
        let status = child.wait().expect("the stand-in is reaped");
        if timed_out {
            // The killed child's pipes close, so what it said before the deadline reaches the
            // report; the wait is bounded in case something it started still holds a pipe.
            while let Ok((which, bytes)) = ends.recv_timeout(std::time::Duration::from_secs(5)) {
                said[which] = bytes;
            }
        }
        let [stdout, stderr] = said.map(|bytes| String::from_utf8_lossy(&bytes).into_owned());
        StandInRun {
            status,
            timed_out,
            stdout,
            stderr,
        }
    }

    /// Not a test: the write `each_deep_card_write_fits_a_worker_stack` runs in a process of
    /// its own. Ignored so a normal run reports it skipped; with no case named, as in a bulk run
    /// of ignored tests, it runs nothing.
    #[test]
    #[ignore = "run by each_deep_card_write_fits_a_worker_stack in a process of its own"]
    fn stack_case_stand_in() {
        let Ok(case) = std::env::var(STACK_CASE_ENV) else {
            return;
        };
        let root = std::path::PathBuf::from(
            std::env::var_os(STACK_ROOT_ENV).expect("the parent names the folder"),
        );
        let stack: usize = std::env::var(STACK_BYTES_ENV)
            .expect("the parent names the stack")
            .parse()
            .expect("a byte count");
        // The app's runtime is tokio's default with its 2 MiB workers; this one differs only in
        // its stack. Set before anything starts tauri's own.
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .thread_stack_size(stack)
            .enable_all()
            .build()
            .expect("the stand-in's runtime");
        tauri::async_runtime::set(runtime.handle().clone());
        run_stack_case(&case, &root, stack);
        println!("{LANDED} {case}");
        // Nothing waits on a catch-up still running.
        runtime.shutdown_background();
    }

    /// The IPC commands the stand-in calls.
    fn stack_case_app() -> tauri::App<tauri::test::MockRuntime> {
        tauri::test::mock_builder()
            .invoke_handler(tauri::generate_handler![
                hylla_card_move,
                hylla_card_edit,
                hylla_card_archive,
                hylla_card_restore,
                crate::hylla::hylla_card_answer,
                crate::attachments::hylla_card_create,
                crate::attachments::hylla_card_comment
            ])
            .build(tauri::test::mock_context(tauri::test::noop_assets()))
            .expect("the mock app builds")
    }

    /// Calls `cmd` over Tauri's IPC with `request`, as the front end does.
    fn invoke(
        window: &tauri::WebviewWindow<tauri::test::MockRuntime>,
        cmd: &str,
        request: serde_json::Value,
    ) -> serde_json::Value {
        tauri::test::get_ipc_response(
            window,
            tauri::webview::InvokeRequest {
                cmd: cmd.to_owned(),
                callback: tauri::ipc::CallbackFn(0),
                error: tauri::ipc::CallbackFn(1),
                url: "tauri://localhost".parse().expect("the app origin"),
                body: tauri::ipc::InvokeBody::Json(serde_json::json!({ "request": request })),
                headers: Default::default(),
                invoke_key: tauri::test::INVOKE_KEY.to_owned(),
            },
        )
        .map(|r| r.deserialize::<serde_json::Value>().expect("a json answer"))
        .unwrap_or_else(|refused| panic!("{cmd} refused: {refused}"))
    }

    /// A card in `column` made by `author`, under `parent` when given.
    async fn stack_card(
        state: &HyllaState,
        key: &str,
        author: &str,
        column: &str,
        parent: Option<&hylla_work::WorkNode>,
    ) -> hylla_work::WorkNode {
        let declared = hylla_work::board_columns(state.settings())
            .await
            .expect("columns")
            .declared()
            .expect("declared");
        let limits = hylla_work::WorkLimits::resolve(state.cascade()).expect("limits");
        state
            .work()
            .create_card_referencing(
                hylla_work::NewCard {
                    key: format!("stack-{key}"),
                    author: Author::new(author).expect("author"),
                    title: format!("Stack {key}"),
                    column: column.to_owned(),
                    body: "A card.".to_owned(),
                    to: Vec::new(),
                },
                &declared,
                &limits,
                Vec::new(),
                &[],
                parent.map(|p| &p.id),
            )
            .await
            .expect("a card")
    }

    /// The version of `card` a screen shows now.
    async fn shown_version(state: &HyllaState, card: &hylla_work::WorkNode) -> String {
        state
            .work()
            .node(&card.id)
            .await
            .expect("the card")
            .uuid
            .to_string()
    }

    /// A duty for `who` on `card`, waiting on `blocked_by`; started when `started`.
    async fn stack_duty(
        state: &HyllaState,
        card: &hylla_work::WorkNode,
        who: &str,
        blocked_by: Vec<hylla_model::NodeId>,
        started: bool,
    ) -> hylla_work::Assignment {
        let settings = state.settings();
        let queue = settings
            .board_queue()
            .await
            .expect("read")
            .expect("the app declares its queue");
        let names = settings.board_names().await.expect("names");
        let sight = hylla_work::Sight::new(hylla_work::Reader::Agent, Default::default());
        let columns = hylla_work::board_columns(settings).await.expect("columns");
        let settled = hylla_work::board_settled(settings).await.expect("settled");
        let rules = hylla_work::QueueRules {
            queue: &queue,
            sight: &sight,
            names: &names,
            columns: &columns,
            settled: &settled,
        };
        let state_of = |means| {
            queue
                .states
                .iter()
                .find(|s| s.means == means)
                .expect("declared")
                .name
                .clone()
        };
        let limits = hylla_work::WorkLimits::resolve(state.cascade()).expect("limits");
        let row = state
            .work()
            .assignment_set(
                hylla_work::AssignmentSet {
                    card: card.id.clone(),
                    duty: None,
                    owner: Some("orch".to_owned()),
                    assignee: Some(who.to_owned()),
                    rank: Some(1),
                    state: state_of(hylla_settings::QueueStateMeans::Waiting),
                    blocked_by,
                    scope: "scope".to_owned(),
                    author: Author::new("orch").expect("author"),
                },
                None,
                rules,
                &[who.to_owned()],
                &limits,
            )
            .await
            .expect("the duty");
        if !started {
            return row;
        }
        state
            .work()
            .assignment_report(
                who,
                &row.id,
                row.version,
                &state_of(hylla_settings::QueueStateMeans::Active),
                None,
                rules,
                &limits,
            )
            .await
            .expect("started")
    }

    /// What a stack case sends, and what it checks once the write has landed.
    #[derive(Default)]
    struct StackWrite {
        /// The command; empty for `finish_done`, which calls the board's move itself.
        cmd: &'static str,
        request: serde_json::Value,
        /// A card and the column it is in after the write.
        column: Option<(hylla_work::WorkNode, &'static str)>,
        /// The card whose waiting duty the write frees.
        freed: Option<hylla_work::WorkNode>,
        /// A field of the answer and the value it holds.
        answered: Option<(&'static str, serde_json::Value)>,
        /// The answer names a node written with one link.
        linked: bool,
        /// The settings request the write decides: its card, the setting it asks for, and that
        /// setting's value once the decision's catch-up has ended, `None` when it was denied.
        decided: Option<(String, &'static str, Option<serde_json::Value>)>,
    }

    /// A link to the card `other`, as the composer sends one.
    fn link_to(other: &hylla_work::WorkNode) -> serde_json::Value {
        serde_json::json!([{
            "key": "other",
            "target": { "kind": "card", "id": other.id.as_str() },
        }])
    }

    /// Seeds the write `write` in `state` and says what to send.
    async fn seed_stack_write(state: &HyllaState, write: &str) -> StackWrite {
        let developer = crate::hylla::DEVELOPER;
        match write {
            "nested_move" => {
                let parent = stack_card(state, "parent", "orchestrator", "ready", None).await;
                let child =
                    stack_card(state, "child", "orchestrator", "ready", Some(&parent)).await;
                stack_card(state, "grandchild", "orchestrator", "blocked", Some(&child)).await;
                StackWrite {
                    cmd: "hylla_card_move",
                    request: serde_json::json!({
                        "card_id": child.id.as_str(),
                        "card_version": shown_version(state, &child).await,
                        "column": "waiting_on_human",
                    }),
                    column: Some((child, "waiting_on_human")),
                    ..StackWrite::default()
                }
            }
            "enter_running" => {
                let ticket = stack_card(state, "ticket", "orchestrator", "backlog", None).await;
                let under =
                    stack_card(state, "under", "orchestrator", "backlog", Some(&ticket)).await;
                stack_duty(state, &under, "b-an1", Vec::new(), false).await;
                StackWrite {
                    cmd: "hylla_card_move",
                    request: serde_json::json!({
                        "card_id": ticket.id.as_str(),
                        "card_version": shown_version(state, &ticket).await,
                        "column": "running",
                    }),
                    // The free card under the ticket entered with it.
                    column: Some((under, "running")),
                    ..StackWrite::default()
                }
            }
            "finish_done" | "done_over_ipc" => {
                let a = stack_card(state, "a", "orchestrator", "ready", None).await;
                let b = stack_card(state, "b", "orchestrator", "ready", None).await;
                let r1 = stack_duty(state, &a, "b-an1", Vec::new(), true).await;
                let waiting = stack_duty(state, &b, "b-an2", vec![r1.id.clone()], false).await;
                // Not yet handed over, so the check after the write sees what it freed.
                assert!(waiting.record.offer.is_none(), "{waiting:?}");
                let (cmd, request) = if write == "finish_done" {
                    ("", serde_json::Value::Null)
                } else {
                    (
                        "hylla_card_move",
                        serde_json::json!({
                            "card_id": a.id.as_str(),
                            "card_version": shown_version(state, &a).await,
                            "column": "done",
                        }),
                    )
                };
                StackWrite {
                    cmd,
                    request,
                    column: Some((a, "done")),
                    freed: Some(b),
                    ..StackWrite::default()
                }
            }
            "edit_links" => {
                let own = stack_card(state, "own", developer, "ready", None).await;
                let other = stack_card(state, "other", "orchestrator", "ready", None).await;
                StackWrite {
                    cmd: "hylla_card_edit",
                    request: serde_json::json!({
                        "card_id": own.id.as_str(),
                        "card_version": shown_version(state, &own).await,
                        "title": "Stack own, edited",
                        "body": "Edited, with a link to the other card.",
                        "links": link_to(&other),
                    }),
                    ..StackWrite::default()
                }
            }
            "answer" => {
                let (card_id, question_id) =
                    crate::hylla::seed_board_question(state.work(), "stack-answer").await;
                StackWrite {
                    cmd: "hylla_card_answer",
                    request: serde_json::json!({
                        "card_id": card_id,
                        "question_id": question_id,
                        "text": "This one.",
                    }),
                    ..StackWrite::default()
                }
            }
            "approve" | "deny" => {
                const SETTING: &str = "probe.stack";
                let (card_id, question_id) = crate::hylla::seed_settings_request(
                    state.work(),
                    state.settings(),
                    SETTING,
                    serde_json::json!(true),
                )
                .await;
                let (text, applied) = if write == "approve" {
                    ("", Some(serde_json::json!(true)))
                } else {
                    ("Not this one.", None)
                };
                StackWrite {
                    cmd: "hylla_card_answer",
                    request: serde_json::json!({
                        "card_id": card_id,
                        "question_id": question_id,
                        "text": text,
                        "decision": write,
                        "to": ["orchestrator"],
                    }),
                    decided: Some((card_id, SETTING, applied)),
                    ..StackWrite::default()
                }
            }
            "archive" | "restore" => {
                let card = stack_card(state, "kept", developer, "ready", None).await;
                let archived = write == "archive";
                let (cmd, version) = if archived {
                    ("hylla_card_archive", shown_version(state, &card).await)
                } else {
                    let off = kanban_card_archive(
                        state.work(),
                        state.settings(),
                        card.id.as_str(),
                        &shown_version(state, &card).await,
                        true,
                        board_person().expect("the person"),
                    )
                    .await
                    .expect("archived before the restore");
                    ("hylla_card_restore", off.version)
                };
                StackWrite {
                    cmd,
                    request: serde_json::json!({
                        "card_id": card.id.as_str(),
                        "card_version": version,
                    }),
                    answered: Some(("archived", serde_json::json!(archived))),
                    ..StackWrite::default()
                }
            }
            "create_link" => {
                let other = stack_card(state, "other", "orchestrator", "ready", None).await;
                StackWrite {
                    cmd: "hylla_card_create",
                    request: serde_json::json!({
                        "key": "stack-made",
                        "title": "Stack made",
                        "body": "Beside [the other card](./ref/other).",
                        "column": "ready",
                        "links": link_to(&other),
                    }),
                    linked: true,
                    ..StackWrite::default()
                }
            }
            "comment_link" => {
                let own = stack_card(state, "own", "orchestrator", "ready", None).await;
                let other = stack_card(state, "other", "orchestrator", "ready", None).await;
                StackWrite {
                    cmd: "hylla_card_comment",
                    request: serde_json::json!({
                        "card_id": own.id.as_str(),
                        "key": "stack-comment",
                        "text": "A note on [the other card](./ref/other).",
                        "links": link_to(&other),
                    }),
                    linked: true,
                    ..StackWrite::default()
                }
            }
            other => panic!("no stack case {other}"),
        }
    }

    /// Sends `request` to `cmd` through the arm a phone's call reaches, on a worker of the
    /// app's runtime, and says what the phone is answered.
    #[cfg(unix)]
    fn phone_send(
        app: &tauri::App<tauri::test::MockRuntime>,
        cmd: &'static str,
        request: serde_json::Value,
    ) -> serde_json::Value {
        // The call takes a connection number from the remote module's shared counter.
        let _fresh = crate::modules::remote::testing::fresh();
        let handle = app.handle().clone();
        let answered = tauri::async_runtime::block_on(tauri::async_runtime::spawn(async move {
            let mut args = serde_json::Map::new();
            args.insert("request".to_owned(), request);
            crate::modules::remote::phone_call(&handle, cmd, args).await
        }))
        .expect("the phone's call ends");
        answered.unwrap_or_else(|refused| panic!("{cmd} refused over the phone's link: {refused}"))
    }

    #[cfg(not(unix))]
    fn phone_send(
        _app: &tauri::App<tauri::test::MockRuntime>,
        cmd: &'static str,
        _request: serde_json::Value,
    ) -> serde_json::Value {
        panic!("{cmd}: the phone's link is served on Unix only")
    }

    /// Seeds `case` in fresh stores under `root` and runs its write on a runtime whose threads
    /// have `stack` bytes: over IPC, through the phone's arm for a `phone_` case, or for
    /// `finish_done` on a thread of that stack. The seed runs on a thread of its own with room to
    /// spare.
    fn run_stack_case(case: &str, root: &std::path::Path, stack: usize) {
        use tauri::Manager as _;

        let (phone, write) = case
            .strip_prefix("phone_")
            .map_or((false, case), |write| (true, write));
        let app = stack_case_app();
        let (state, _storage, sent) = std::thread::scope(|scope| {
            std::thread::Builder::new()
                .stack_size(SEED_STACK)
                .spawn_scoped(scope, || {
                    tauri::async_runtime::block_on(async {
                        let (state, storage) = crate::hylla::test_state(root).await;
                        let sent = seed_stack_write(&state, write).await;
                        (state, storage, sent)
                    })
                })
                .expect("the seed's thread")
                .join()
                .expect("the seed ends")
        });
        app.manage(state);
        app.manage(crate::modules::workspace::WorkspaceRegistry::default());
        let state = app.state::<HyllaState>();
        let answer = if write == "finish_done" {
            let (card, _) = sent.column.as_ref().expect("the card");
            let me = Author::new("b-an1").expect("author");
            let board = hylla_work::Board::new(state.work(), state.settings());
            let moved = std::thread::scope(|scope| {
                std::thread::Builder::new()
                    .stack_size(stack)
                    .spawn_scoped(scope, || {
                        tauri::async_runtime::block_on(board.place_outcome_speaking(
                            card,
                            &me,
                            Some(&me),
                            "done",
                            None,
                        ))
                    })
                    .expect("the move's thread")
                    .join()
                    .expect("the move's thread ends")
            })
            .expect("the session's move lands");
            assert_eq!(moved.finished.len(), 1, "its duty finished: {moved:?}");
            assert_eq!(moved.queue_push_failed, None, "{moved:?}");
            serde_json::Value::Null
        } else if phone {
            phone_send(&app, sent.cmd, sent.request)
        } else {
            let window = tauri::WebviewWindowBuilder::new(&app, "main", Default::default())
                .build()
                .expect("the main window");
            invoke(&window, sent.cmd, sent.request)
        };
        let read = |id: &str| {
            let id = hylla_fe_api::parse_node_id(id).expect("a node id");
            tauri::async_runtime::block_on(state.work().node(&id)).expect("the node")
        };
        if let Some((card, column)) = sent.column {
            let now = read(card.id.as_str());
            assert_eq!(now.column.as_deref(), Some(column), "{case}");
        }
        if let Some(waiting) = sent.freed {
            // The release runs after the move's own write and its failure is only reported
            // beside it, so the freed duty itself is read.
            let row = tauri::async_runtime::block_on(state.work().assignment(&waiting.id, None))
                .expect("read")
                .expect("the waiting duty");
            assert!(row.record.offer.is_some(), "{case}: handed over: {row:?}");
        }
        if let Some((field, want)) = sent.answered {
            assert_eq!(answer[field], want, "{case}: {answer}");
        }
        if sent.linked {
            let node_id = answer["node_id"].as_str().expect("the written node");
            assert_eq!(read(node_id).links.len(), 1, "{case}: the link kept");
        }
        if let Some((card_id, setting, applied)) = sent.decided {
            // The call returns once settings.db holds the decision; the card's row is the
            // catch-up's.
            tauri::async_runtime::block_on(state.card_answer().caught_up());
            let decided = tauri::async_runtime::block_on(
                hylla_work::settings_request::decided_column(state.settings()),
            )
            .expect("the board declares where decided work goes");
            let now = read(&card_id);
            assert_eq!(now.column, Some(decided), "{case}: the catch-up moved it");
            let value = tauri::async_runtime::block_on(state.settings().setting_get(setting))
                .expect("read")
                .map(|row| row.value);
            assert_eq!(value, applied, "{case}");
        }
    }
}
