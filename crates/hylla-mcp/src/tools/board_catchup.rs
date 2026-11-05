//! `hylla_settings_board_catchup_get` and `hylla_settings_board_catchup_set`
//! use the canonical settings approval gate.

use hylla_settings::BoardCatchupSettings;
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::HyllaServer;
use crate::tools::settings::SettingsModelToolError;

/// Required wire bounds; omission and unknown fields are errors.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardCatchupSettingsDto {
    /// Positive ownership lease in milliseconds.
    pub lease_ms: u64,
    /// Positive renewal interval in milliseconds, less than lease_ms.
    pub renew_ms: u64,
    /// Positive recovery rescan interval in milliseconds.
    pub rescan_ms: u64,
    /// Positive maximum recovery items per page.
    pub recovery_page_items: u64,
    /// Positive maximum recovery bytes per page.
    pub recovery_page_bytes: u64,
    /// Positive graceful shutdown budget in milliseconds.
    pub shutdown_ms: u64,
}

impl From<BoardCatchupSettingsDto> for BoardCatchupSettings {
    fn from(dto: BoardCatchupSettingsDto) -> Self {
        let BoardCatchupSettingsDto {
            lease_ms,
            renew_ms,
            rescan_ms,
            recovery_page_items,
            recovery_page_bytes,
            shutdown_ms,
        } = dto;
        Self {
            lease_ms,
            renew_ms,
            rescan_ms,
            recovery_page_items,
            recovery_page_bytes,
            shutdown_ms,
        }
    }
}

impl From<BoardCatchupSettings> for BoardCatchupSettingsDto {
    fn from(settings: BoardCatchupSettings) -> Self {
        let BoardCatchupSettings {
            lease_ms,
            renew_ms,
            rescan_ms,
            recovery_page_items,
            recovery_page_bytes,
            shutdown_ms,
        } = settings;
        Self {
            lease_ms,
            renew_ms,
            rescan_ms,
            recovery_page_items,
            recovery_page_bytes,
            shutdown_ms,
        }
    }
}

/// No arguments are needed to inspect the declaration.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardCatchupSettingsGetParams {}

/// Absence is visible to an administrator; workers must require the row.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardCatchupSettingsGetOutput {
    /// Whether a row is declared.
    pub found: bool,
    /// The validated declaration, when present.
    pub settings: Option<BoardCatchupSettingsDto>,
}

/// The declaration read back from the settings request's scratch copy.
#[derive(Debug, Serialize, JsonSchema)]
pub struct BoardCatchupSettingsSetOutput {
    /// The validated declaration.
    pub settings: BoardCatchupSettingsDto,
}

#[tool_router(router = board_catchup_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Inspects catch-up bounds without guessing an absent declaration.
    #[tool(
        name = "hylla_settings_board_catchup_get",
        description = "Orch-only: reads the declared board catch-up lease, renewal, rescan, recovery page bounds and shutdown budget. Reports absence without defaults."
    )]
    async fn hylla_settings_board_catchup_get_tool(
        &self,
        Parameters(_params): Parameters<BoardCatchupSettingsGetParams>,
    ) -> Result<Json<BoardCatchupSettingsGetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_board_catchup_get")?;
        let settings = self
            .settings_db()?
            .board_catchup()
            .await
            .map_err(SettingsModelToolError::from)?
            .map(BoardCatchupSettingsDto::from);
        Ok(Json(BoardCatchupSettingsGetOutput {
            found: settings.is_some(),
            settings,
        }))
    }

    /// Only the canonical approval route executes this on a scratch copy.
    #[tool(
        name = "hylla_settings_board_catchup_set",
        description = "Orch-only: declares board catch-up bounds. Every field must be positive and renew_ms must be less than lease_ms. The shipped values are editable policy, not measured optimal bounds."
    )]
    async fn hylla_settings_board_catchup_set_tool(
        &self,
        Parameters(params): Parameters<BoardCatchupSettingsDto>,
    ) -> Result<Json<BoardCatchupSettingsSetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_board_catchup_set")?;
        let db = self.settings_db()?;
        db.board_catchup_set(&params.into())
            .await
            .map_err(SettingsModelToolError::from)?;
        let settings = db
            .require_board_catchup()
            .await
            .map_err(SettingsModelToolError::from)?;
        Ok(Json(BoardCatchupSettingsSetOutput {
            settings: settings.into(),
        }))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::registry::{self, AuthorityClass, ToolCategory};
    use crate::tools::settings_request::needs_approval;

    #[test]
    fn catchup_uses_the_same_approval_and_authority_route_as_board_search() {
        for (catchup, search) in [
            (
                "hylla_settings_board_catchup_get",
                "hylla_settings_board_search_get",
            ),
            (
                "hylla_settings_board_catchup_set",
                "hylla_settings_board_search_set",
            ),
        ] {
            let spec = registry::find(catchup).expect("registered");
            let control = registry::find(search).expect("canonical control");
            assert_eq!(spec.category, ToolCategory::Settings);
            assert_eq!(spec.authority, AuthorityClass::Sm);
            assert_eq!(spec.mutating, control.mutating);
            assert_eq!(needs_approval(catchup), needs_approval(search));
            assert!(
                HyllaServer::combined_tool_router()
                    .list_all()
                    .iter()
                    .any(|tool| tool.name.as_ref() == catchup)
            );
        }
        assert!(needs_approval("hylla_settings_board_catchup_set"));
        assert!(!needs_approval("hylla_settings_board_catchup_get"));
    }

    #[test]
    fn wire_and_settings_preserve_every_declared_field() {
        let declared = BoardCatchupSettings {
            lease_ms: 11,
            renew_ms: 2,
            rescan_ms: 3,
            recovery_page_items: 4,
            recovery_page_bytes: 5,
            shutdown_ms: 6,
        };
        let dto = BoardCatchupSettingsDto::from(declared);
        assert_eq!(
            serde_json::to_value(dto).expect("wire"),
            serde_json::to_value(declared).expect("row")
        );
        assert_eq!(BoardCatchupSettings::from(dto), declared);
        assert!(serde_json::from_value::<BoardCatchupSettingsDto>(serde_json::json!({})).is_err());
        let mut unknown = serde_json::to_value(dto).expect("wire");
        unknown["typo"] = serde_json::json!(1);
        assert!(serde_json::from_value::<BoardCatchupSettingsDto>(unknown).is_err());
    }
}
