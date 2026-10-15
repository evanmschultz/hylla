//! `hylla_admin_phone_link_{get,set}` and
//! `hylla_admin_phone_link_network_check_{get,set}` — orchestrator MCP surface
//! for the phone link's settings.db rows.
//!
//! The write goes through [`hylla_settings::SettingsDb::phone_link_set`], the
//! same validated write the desktop app uses, so an every-network listen
//! address or a malformed command is refused here exactly as it is there. A
//! running desktop re-reads the row and applies it without a relaunch.
//!
//! The network check is written only with the person's yes to that exact
//! change (DL-631 item 2), claimed through the board as a column change is.

use hylla_settings::{
    InvalidPhoneLink, PhoneLink, PhoneLinkCasError, PhoneLinkError, PhoneLinkTuning,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
use crate::tools::card::{CardToolError, writer};
use crate::tools::settings::SettingsModelToolError;

/// Why a phone-link call failed, as the caller must branch on it.
#[derive(Debug, thiserror::Error)]
pub(crate) enum PhoneLinkToolError {
    /// The declaration was refused whole; nothing was written.
    #[error("{}", refused.join("\n"))]
    Invalid {
        /// One line per refusal, each naming its field.
        refused: Vec<String>,
    },
    /// No `settings.db` is wired, or it refused the operation.
    #[error(transparent)]
    Settings(#[from] SettingsModelToolError),
    /// The person's yes is missing, spent, or cannot be checked.
    #[error(transparent)]
    Approval(#[from] CardToolError),
    /// The row was saved elsewhere after it was read, so the approved change
    /// was not applied over it. The yes was spent before the write and is
    /// gone: asking again is the way forward.
    #[error(
        "phone_link was saved elsewhere after this change was read, so nothing was written and that save stands; the approval {approved_by} is spent: read the row again and ask the person again"
    )]
    Changed {
        /// The answer whose yes this attempt spent.
        approved_by: String,
    },
}

impl From<PhoneLinkError> for PhoneLinkToolError {
    fn from(err: PhoneLinkError) -> Self {
        match err {
            PhoneLinkError::Invalid(refused) => Self::Invalid {
                refused: refused.iter().map(InvalidPhoneLink::to_string).collect(),
            },
            PhoneLinkError::Settings(e) => Self::Settings(e.into()),
        }
    }
}

impl From<hylla_settings::SettingsError> for PhoneLinkToolError {
    fn from(err: hylla_settings::SettingsError) -> Self {
        Self::Settings(err.into())
    }
}

impl From<PhoneLinkToolError> for rmcp::ErrorData {
    fn from(err: PhoneLinkToolError) -> Self {
        let message = err.to_string();
        match err {
            PhoneLinkToolError::Invalid { refused } => rmcp::ErrorData::invalid_params(
                message,
                Some(serde_json::json!({
                    "hylla_error": "invalid-phone-link",
                    "refused": refused,
                })),
            ),
            PhoneLinkToolError::Settings(inner) => inner.into(),
            PhoneLinkToolError::Approval(inner) => inner.into(),
            PhoneLinkToolError::Changed { approved_by } => rmcp::ErrorData::invalid_request(
                message,
                Some(serde_json::json!({
                    "hylla_error": "phone-link-changed",
                    "approval_spent": approved_by,
                })),
            ),
        }
    }
}

/// Wire mirror of [`PhoneLink`]. Local because the settings type derives no
/// `JsonSchema`; the conversions destructure exhaustively so a field added on
/// either side breaks this build instead of silently leaving the wire.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhoneLinkDto {
    /// Whether the desktop listens for the phone.
    pub enabled: bool,
    /// `ip:port` on one specific address, IPv6 bracketed. `0.0.0.0`, `::` and
    /// `::ffff:0.0.0.0` mean every network and are refused.
    pub listen: Option<String>,
    /// Commands the phone may start. Empty: no shell of its own — it can
    /// only watch and type into terminals the desktop opened.
    pub commands: Vec<String>,
    /// Every bound the link observes; all required.
    pub tuning: PhoneLinkTuningDto,
}

/// Wire mirror of [`PhoneLinkTuning`].
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PhoneLinkTuningDto {
    pub origins: Vec<String>,
    pub pairing_ttl_secs: u64,
    pub device_ttl_secs: u64,
    pub expiry_recheck_secs: u64,
    /// How often a running desktop re-reads this row; an edit made here takes
    /// effect within this many milliseconds. 0 is refused.
    pub settings_recheck_ms: u64,
    pub replay_ring_bytes: u64,
    pub broadcast_chunks: u64,
    pub osc_selectors: Vec<u64>,
    pub osc_max_bytes: u64,
    pub reply_hold_max: u64,
    pub typing_hold_ms: u64,
    pub typing_wait_limit_ms: u64,
    pub typing_queue_max: u64,
    /// How long a full-screen program is kept a row taller to make it redraw
    /// for a phone, in milliseconds. 0 is refused when the link starts.
    pub repaint_hold_ms: u64,
    pub outbound_frames: u64,
    pub concurrent_calls: u64,
    /// The largest app frame either end sends or accepts, in bytes; ADMIT
    /// carries it to the phone.
    pub max_frame_bytes: u64,
    /// The most bytes one answer frame carries; a larger answer is read by the
    /// phone in parts of this size. At most one frame's worth.
    pub reply_part_bytes: u64,
    /// The most answer bytes one phone may have held at once; past it the
    /// answer is refused by name, never cut short.
    pub held_reply_bytes: u64,
    /// How long a held answer nobody reads is kept, in milliseconds.
    pub held_reply_idle_ms: u64,
    pub pending_handshakes: u64,
    pub handshakes_per_source: u64,
    pub handshake_window_secs: u64,
    pub failed_auths_before_revoke: u64,
    pub record_buckets: Vec<u64>,
    pub keystroke_tick_ms: u64,
    pub keystroke_chaff_min_ms: u64,
    pub keystroke_chaff_max_ms: u64,
    pub keystroke_record_bytes: u64,
}

impl From<PhoneLinkDto> for PhoneLink {
    fn from(d: PhoneLinkDto) -> Self {
        let PhoneLinkDto {
            enabled,
            listen,
            commands,
            tuning,
        } = d;
        let PhoneLinkTuningDto {
            origins,
            pairing_ttl_secs,
            device_ttl_secs,
            expiry_recheck_secs,
            settings_recheck_ms,
            replay_ring_bytes,
            broadcast_chunks,
            osc_selectors,
            osc_max_bytes,
            reply_hold_max,
            typing_hold_ms,
            typing_wait_limit_ms,
            typing_queue_max,
            repaint_hold_ms,
            outbound_frames,
            concurrent_calls,
            max_frame_bytes,
            reply_part_bytes,
            held_reply_bytes,
            held_reply_idle_ms,
            pending_handshakes,
            handshakes_per_source,
            handshake_window_secs,
            failed_auths_before_revoke,
            record_buckets,
            keystroke_tick_ms,
            keystroke_chaff_min_ms,
            keystroke_chaff_max_ms,
            keystroke_record_bytes,
        } = tuning;
        PhoneLink {
            enabled,
            listen,
            commands,
            tuning: PhoneLinkTuning {
                origins,
                pairing_ttl_secs,
                device_ttl_secs,
                expiry_recheck_secs,
                settings_recheck_ms,
                replay_ring_bytes,
                broadcast_chunks,
                osc_selectors,
                osc_max_bytes,
                reply_hold_max,
                typing_hold_ms,
                typing_wait_limit_ms,
                typing_queue_max,
                repaint_hold_ms,
                outbound_frames,
                concurrent_calls,
                max_frame_bytes,
                reply_part_bytes,
                held_reply_bytes,
                held_reply_idle_ms,
                pending_handshakes,
                handshakes_per_source,
                handshake_window_secs,
                failed_auths_before_revoke,
                record_buckets,
                keystroke_tick_ms,
                keystroke_chaff_min_ms,
                keystroke_chaff_max_ms,
                keystroke_record_bytes,
            },
        }
    }
}

impl From<PhoneLink> for PhoneLinkDto {
    fn from(s: PhoneLink) -> Self {
        let PhoneLink {
            enabled,
            listen,
            commands,
            tuning,
        } = s;
        let PhoneLinkTuning {
            origins,
            pairing_ttl_secs,
            device_ttl_secs,
            expiry_recheck_secs,
            settings_recheck_ms,
            replay_ring_bytes,
            broadcast_chunks,
            osc_selectors,
            osc_max_bytes,
            reply_hold_max,
            typing_hold_ms,
            typing_wait_limit_ms,
            typing_queue_max,
            repaint_hold_ms,
            outbound_frames,
            concurrent_calls,
            max_frame_bytes,
            reply_part_bytes,
            held_reply_bytes,
            held_reply_idle_ms,
            pending_handshakes,
            handshakes_per_source,
            handshake_window_secs,
            failed_auths_before_revoke,
            record_buckets,
            keystroke_tick_ms,
            keystroke_chaff_min_ms,
            keystroke_chaff_max_ms,
            keystroke_record_bytes,
        } = tuning;
        PhoneLinkDto {
            enabled,
            listen,
            commands,
            tuning: PhoneLinkTuningDto {
                origins,
                pairing_ttl_secs,
                device_ttl_secs,
                expiry_recheck_secs,
                settings_recheck_ms,
                replay_ring_bytes,
                broadcast_chunks,
                osc_selectors,
                osc_max_bytes,
                reply_hold_max,
                typing_hold_ms,
                typing_wait_limit_ms,
                typing_queue_max,
                repaint_hold_ms,
                outbound_frames,
                concurrent_calls,
                max_frame_bytes,
                reply_part_bytes,
                held_reply_bytes,
                held_reply_idle_ms,
                pending_handshakes,
                handshakes_per_source,
                handshake_window_secs,
                failed_auths_before_revoke,
                record_buckets,
                keystroke_tick_ms,
                keystroke_chaff_min_ms,
                keystroke_chaff_max_ms,
                keystroke_record_bytes,
            },
        }
    }
}

/// Reads the phone link row.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminPhoneLinkGetParams {}

/// Replaces the phone link row whole, with the person's yes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminPhoneLinkSetParams {
    /// The complete declaration.
    pub phone_link: PhoneLinkDto,
    /// The `node_id` of the person's answer approving exactly this change: an
    /// answer written by the person, beginning with "yes", to a question
    /// (hylla_question_ask) whose text says "set", then `phone_link`, then
    /// each field that changes, by its name and then its new value, in the
    /// declaration's order. A list is its items in order, and an empty list
    /// or an absent value is "none". One answer approves one change.
    pub approved_by: String,
    /// Who makes the change: the agent asking, never the person.
    pub author: String,
}

/// A value as a question names it: words, never punctuation alone, so an
/// empty list or an absent address is still something the question must say.
fn said(value: &serde_json::Value) -> String {
    match value {
        serde_json::Value::Null => "none".to_owned(),
        serde_json::Value::String(s) if s.trim().is_empty() => "none".to_owned(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Array(items) if items.is_empty() => "none".to_owned(),
        serde_json::Value::Array(items) => items.iter().map(said).collect::<Vec<_>>().join(" "),
        other => other.to_string(),
    }
}

/// Each field `after` changes from `before`, as its name and then its new
/// value, in the declaration's order; tuning fields by their own names.
fn changes(before: &PhoneLinkDto, after: &PhoneLinkDto) -> Result<Vec<String>, PhoneLinkToolError> {
    let flat =
        |dto: &PhoneLinkDto| -> Result<Vec<(String, serde_json::Value)>, PhoneLinkToolError> {
            let serde_json::Value::Object(top) =
                serde_json::to_value(dto).map_err(|e| PhoneLinkToolError::Invalid {
                    refused: vec![format!("phone_link: {e}")],
                })?
            else {
                return Err(PhoneLinkToolError::Invalid {
                    refused: vec!["phone_link: not an object".to_owned()],
                });
            };
            let mut fields = Vec::new();
            for (name, value) in top {
                match value {
                    serde_json::Value::Object(tuning) => fields.extend(tuning),
                    value => fields.push((name, value)),
                }
            }
            Ok(fields)
        };
    let before = flat(before)?;
    Ok(flat(after)?
        .into_iter()
        .zip(before)
        .filter(|((_, now), (_, was))| now != was)
        .flat_map(|((name, now), _)| [name, said(&now)])
        .collect())
}

/// The phone link row as a change to it was read.
#[derive(Debug, Clone)]
pub(crate) struct PhoneLinkRead {
    /// The row's JSON as stored; `None` when no row exists.
    stored: Option<serde_json::Value>,
    /// What the question's changes are counted from.
    before: PhoneLinkDto,
}

/// The stored row, or its absence, never a fabricated default.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminPhoneLinkGetOutput {
    /// `false` when no row exists: the link is off.
    pub found: bool,
    /// The stored declaration when `found`.
    pub phone_link: Option<PhoneLinkDto>,
}

/// The declaration as stored.
#[derive(Debug, Serialize, JsonSchema)]
pub struct AdminPhoneLinkSetOutput {
    /// What the row now holds.
    pub phone_link: PhoneLinkDto,
}

/// Reads how often the desktop looks whether its networks changed.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminPhoneLinkNetworkCheckGetParams {}

/// The stored network check, or its absence, never a fabricated default.
#[derive(Debug, Serialize, JsonSchema, PartialEq, Eq)]
pub struct AdminPhoneLinkNetworkCheckOutput {
    /// `false` when no row exists: the desktop then sees a network change only
    /// at its next expiry recheck, and its Settings › Pairing says so.
    pub found: bool,
    /// Milliseconds between looks, when `found`.
    pub every_ms: Option<u64>,
}

/// Sets the network check, with the person's yes.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AdminPhoneLinkNetworkCheckSetParams {
    /// Milliseconds between looks; 1 or more.
    pub every_ms: u64,
    /// The `node_id` of the person's answer approving exactly this change: an
    /// answer written by the person, beginning with "yes", to a question
    /// (hylla_question_ask) whose text says "set", then
    /// `phone_link_network_check`, then the value, in that order. One answer
    /// approves one change.
    pub approved_by: String,
    /// Who makes the change: the agent asking, never the person.
    pub author: String,
}

impl HyllaServer {
    pub(crate) async fn run_admin_phone_link_network_check_get(
        &self,
    ) -> Result<AdminPhoneLinkNetworkCheckOutput, PhoneLinkToolError> {
        let stored = self.settings_db()?.network_check().await?;
        Ok(AdminPhoneLinkNetworkCheckOutput {
            found: stored.is_some(),
            every_ms: stored.map(|c| c.every_ms.get()),
        })
    }

    /// Refuses 0 before the approval is spent, then spends it, then writes.
    pub(crate) async fn run_admin_phone_link_network_check_set(
        &self,
        params: AdminPhoneLinkNetworkCheckSetParams,
    ) -> Result<AdminPhoneLinkNetworkCheckOutput, PhoneLinkToolError> {
        const TOOL: &str = "hylla_admin_phone_link_network_check_set";
        let every_ms = std::num::NonZeroU64::new(params.every_ms).ok_or_else(|| {
            PhoneLinkToolError::Invalid {
                refused: vec!["every_ms: 0 would never look; use 1 or more".to_owned()],
            }
        })?;
        let author = writer(TOOL, params.author)?;
        let approved_by = super::search::parse_node_id(params.approved_by);
        let db = self.settings_db()?;
        self.board_for(TOOL)?
            .approve_setting_change(
                hylla_settings::PHONE_LINK_NETWORK_CHECK_KEY,
                &[every_ms.to_string()],
                &approved_by,
                &author,
            )
            .await
            .map_err(|source| CardToolError::board(TOOL, source))?;
        db.network_check_set(hylla_settings::NetworkCheck { every_ms })
            .await?;
        self.run_admin_phone_link_network_check_get().await
    }

    async fn run_admin_phone_link_get(
        &self,
        _params: AdminPhoneLinkGetParams,
    ) -> Result<AdminPhoneLinkGetOutput, PhoneLinkToolError> {
        let stored = self.settings_db()?.phone_link().await?;
        Ok(AdminPhoneLinkGetOutput {
            found: stored.is_some(),
            phone_link: stored.map(Into::into),
        })
    }

    /// The row a change is approved against: as stored, for the write to
    /// compare against, and as the question reads it — the shipped row when
    /// none is stored or the stored one does not parse.
    pub(crate) async fn phone_link_read_for_change(
        &self,
    ) -> Result<PhoneLinkRead, PhoneLinkToolError> {
        let stored = self
            .settings_db()?
            .setting_get(hylla_settings::PHONE_LINK_KEY)
            .await?
            .map(|entry| entry.value);
        let before = match stored
            .as_ref()
            .and_then(|v| serde_json::from_value::<PhoneLink>(v.clone()).ok())
        {
            Some(link) => link.into(),
            None => hylla_settings::shipped_phone_link()?.into(),
        };
        Ok(PhoneLinkRead { stored, before })
    }

    /// Reads the row, then applies the approved change to it.
    pub(crate) async fn run_admin_phone_link_set(
        &self,
        params: AdminPhoneLinkSetParams,
    ) -> Result<AdminPhoneLinkSetOutput, PhoneLinkToolError> {
        let read = self.phone_link_read_for_change().await?;
        self.phone_link_set_against(read, params).await
    }

    /// Refuses an invalid declaration before the approval is spent, then
    /// spends it, then writes only if the row is still the one read. The
    /// question names what changes from that row, so the write changes those
    /// fields and nothing else: a save made since is never overwritten.
    pub(crate) async fn phone_link_set_against(
        &self,
        read: PhoneLinkRead,
        params: AdminPhoneLinkSetParams,
    ) -> Result<AdminPhoneLinkSetOutput, PhoneLinkToolError> {
        const TOOL: &str = "hylla_admin_phone_link_set";
        let wanted = params.phone_link.clone();
        let link: PhoneLink = params.phone_link.into();
        link.validate().map_err(PhoneLinkError::Invalid)?;
        let author = writer(TOOL, params.author)?;
        let spent = params.approved_by.clone();
        let approved_by = super::search::parse_node_id(params.approved_by);
        let db = self.settings_db()?;
        self.board_for(TOOL)?
            .approve_setting_change(
                hylla_settings::PHONE_LINK_KEY,
                &changes(&read.before, &wanted)?,
                &approved_by,
                &author,
            )
            .await
            .map_err(|source| CardToolError::board(TOOL, source))?;
        db.phone_link_set_if(read.stored.as_ref(), &link)
            .await
            .map_err(|e| match e {
                PhoneLinkCasError::Changed => PhoneLinkToolError::Changed { approved_by: spent },
                PhoneLinkCasError::Invalid(refused) => PhoneLinkError::Invalid(refused).into(),
                PhoneLinkCasError::Settings(e) => e.into(),
            })?;
        Ok(AdminPhoneLinkSetOutput {
            phone_link: link.into(),
        })
    }
}

#[tool_router(router = admin_phone_link_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Reads the phone link settings.
    #[tool(
        name = "hylla_admin_phone_link_get",
        description = "Orch-only: reads the Pairing settings: on/off, listen address, \
                       commands the phone may start, and its bounds."
    )]
    async fn hylla_admin_phone_link_get_tool(
        &self,
        Parameters(params): Parameters<AdminPhoneLinkGetParams>,
    ) -> Result<Json<AdminPhoneLinkGetOutput>, rmcp::ErrorData> {
        self.run_admin_phone_link_get(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Validates and saves the phone link settings.
    #[tool(
        name = "hylla_admin_phone_link_set",
        description = "Orch-only: validates and saves the Pairing settings, only with the \
                       person's yes: approved_by is the node_id of their answer, beginning \
                       with \"yes\", to a question (hylla_question_ask) whose text says set, \
                       then phone_link, then each changed field's name and new value, in the \
                       declaration's order (a list as its items, empty or absent as none). \
                       One answer approves one change. A listen address meaning every \
                       network (0.0.0.0, ::) is refused before the yes is spent. An empty \
                       commands list gives the phone no shell. Only the approved fields \
                       change: if the row is saved elsewhere after it is read, nothing is \
                       written, the error is phone-link-changed, and the yes is spent. A \
                       running desktop applies the change within tuning.settings_recheck_ms, \
                       without a relaunch."
    )]
    async fn hylla_admin_phone_link_set_tool(
        &self,
        Parameters(params): Parameters<AdminPhoneLinkSetParams>,
    ) -> Result<Json<AdminPhoneLinkSetOutput>, rmcp::ErrorData> {
        self.run_admin_phone_link_set(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Reads the network check.
    #[tool(
        name = "hylla_admin_phone_link_network_check_get",
        description = "Orch-only: reads phone_link_network_check, how often the desktop looks \
                       whether its Wi-Fi or Tailscale changed, in milliseconds. Absent means a \
                       network change is seen only at the next expiry recheck."
    )]
    async fn hylla_admin_phone_link_network_check_get_tool(
        &self,
        Parameters(_params): Parameters<AdminPhoneLinkNetworkCheckGetParams>,
    ) -> Result<Json<AdminPhoneLinkNetworkCheckOutput>, rmcp::ErrorData> {
        self.run_admin_phone_link_network_check_get()
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Sets the network check, only with the person's yes.
    #[tool(
        name = "hylla_admin_phone_link_network_check_set",
        description = "Orch-only: sets phone_link_network_check (every_ms >= 1), only with the \
                       person's yes: approved_by is the node_id of their answer, beginning \
                       with \"yes\", to a question (hylla_question_ask) whose text says set, \
                       then phone_link_network_check, then the value, in order. One answer \
                       approves one change. Anything less is refused naming what is missing, \
                       with the person's reason when they said no; nothing is written."
    )]
    async fn hylla_admin_phone_link_network_check_set_tool(
        &self,
        Parameters(params): Parameters<AdminPhoneLinkNetworkCheckSetParams>,
    ) -> Result<Json<AdminPhoneLinkNetworkCheckOutput>, rmcp::ErrorData> {
        self.run_admin_phone_link_network_check_set(params)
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

    async fn orch_server() -> HyllaServer {
        let storage = SqliteStorage::open_in_memory().await.expect("open storage");
        storage.ensure_schema().await.expect("ensure_schema");
        let settings = SettingsDb::open_in_memory().await.expect("open settings");
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage)).with_settings(settings)
    }

    fn on(listen: &str) -> PhoneLinkDto {
        PhoneLinkDto {
            enabled: true,
            listen: Some(listen.to_owned()),
            ..hylla_settings::shipped_phone_link()
                .expect("seed parses")
                .into()
        }
    }

    fn set(phone_link: PhoneLinkDto) -> AdminPhoneLinkSetParams {
        AdminPhoneLinkSetParams {
            phone_link,
            approved_by: "work:answer:none".to_owned(),
            author: "orchestrator".to_owned(),
        }
    }

    /// The question names what changes from the shipped row, field by field in
    /// the declaration's order, and nothing that stays.
    #[test]
    fn a_question_names_each_changed_field_then_its_value_in_order() {
        let shipped: PhoneLinkDto = hylla_settings::shipped_phone_link()
            .expect("seed parses")
            .into();
        let mut next = on("100.109.253.88:4960");
        next.commands = vec!["zsh".to_owned(), "claude".to_owned()];
        next.tuning.settings_recheck_ms = 250;
        let mut back = next.clone();
        back.listen = None;
        back.commands = Vec::new();
        assert_eq!(
            (
                changes(&shipped, &next).expect("changes"),
                changes(&next, &back).expect("changes"),
                changes(&shipped, &shipped).expect("none"),
            ),
            (
                [
                    "enabled",
                    "true",
                    "listen",
                    "100.109.253.88:4960",
                    "commands",
                    "zsh claude",
                    "settings_recheck_ms",
                    "250",
                ]
                .map(str::to_owned)
                .to_vec(),
                ["listen", "none", "commands", "none"]
                    .map(str::to_owned)
                    .to_vec(),
                Vec::<String>::new(),
            )
        );
    }

    #[tokio::test]
    async fn the_absent_row_reads_as_not_found() {
        let server = orch_server().await;
        let absent = server
            .run_admin_phone_link_get(AdminPhoneLinkGetParams {})
            .await
            .expect("get");
        assert!(!absent.found && absent.phone_link.is_none());
    }

    #[tokio::test]
    async fn every_network_is_refused_over_mcp_and_nothing_is_written() {
        let server = orch_server().await;
        for listen in ["0.0.0.0:4960", "[::]:4960", "[::ffff:0.0.0.0]:4960"] {
            let err = server
                .run_admin_phone_link_set(set(on(listen)))
                .await
                .expect_err("refused");
            let wire = rmcp::ErrorData::from(err);
            assert_eq!(
                wire.data.as_ref().and_then(|d| d["hylla_error"].as_str()),
                Some("invalid-phone-link"),
                "{listen}"
            );
            assert!(wire.message.contains("every network"), "{}", wire.message);
        }
        let got = server
            .run_admin_phone_link_get(AdminPhoneLinkGetParams {})
            .await
            .expect("get");
        assert!(!got.found, "a refused set wrote a row");
    }

    #[test]
    fn an_unknown_field_is_refused_rather_than_dropped() {
        let mut row = serde_json::to_value(on("127.0.0.1:4960")).expect("json");
        row["bind"] = serde_json::json!("0.0.0.0:4960");
        let err = serde_json::from_value::<PhoneLinkDto>(row).expect_err("refused");
        assert!(err.to_string().contains("unknown field"), "{err}");
    }
}
