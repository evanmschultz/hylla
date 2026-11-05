//! `hylla_settings_board_delivery_get` and `hylla_settings_board_delivery_set`
//! use the canonical settings approval route.

use crate::HyllaServer;
use crate::tools::settings::SettingsModelToolError;
use hylla_settings::{BoardDeliverySettings, BoardDeliveryState};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryStateDto {
    Active,
    Archived,
    Waiting,
}

impl From<DeliveryStateDto> for BoardDeliveryState {
    fn from(value: DeliveryStateDto) -> Self {
        match value {
            DeliveryStateDto::Active => Self::Active,
            DeliveryStateDto::Archived => Self::Archived,
            DeliveryStateDto::Waiting => Self::Waiting,
        }
    }
}
impl From<BoardDeliveryState> for DeliveryStateDto {
    fn from(value: BoardDeliveryState) -> Self {
        match value {
            BoardDeliveryState::Active => Self::Active,
            BoardDeliveryState::Archived => Self::Archived,
            BoardDeliveryState::Waiting => Self::Waiting,
        }
    }
}

/// Either matching list suppresses delivery; empty lists allow eligible items.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct BoardDeliveryDto {
    pub skip_states: Vec<DeliveryStateDto>,
    pub skip_columns: Vec<String>,
}
impl From<BoardDeliveryDto> for BoardDeliverySettings {
    fn from(value: BoardDeliveryDto) -> Self {
        let BoardDeliveryDto {
            skip_states,
            skip_columns,
        } = value;
        Self {
            skip_states: skip_states.into_iter().map(Into::into).collect(),
            skip_columns,
        }
    }
}
impl From<BoardDeliverySettings> for BoardDeliveryDto {
    fn from(value: BoardDeliverySettings) -> Self {
        let BoardDeliverySettings {
            skip_states,
            skip_columns,
        } = value;
        Self {
            skip_states: skip_states.into_iter().map(Into::into).collect(),
            skip_columns,
        }
    }
}
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeliveryGetParams {}
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeliveryGetOutput {
    pub found: bool,
    pub settings: Option<BoardDeliveryDto>,
}
#[derive(Debug, Serialize, JsonSchema)]
pub struct DeliverySetOutput {
    pub settings: BoardDeliveryDto,
}

#[tool_router(router = board_delivery_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    #[tool(
        name = "hylla_settings_board_delivery_get",
        description = "Orch-only: reads declared board delivery exclusions. Items on matching card states or columns are not delivered and need no acknowledgement. Reports absence without defaults."
    )]
    async fn hylla_settings_board_delivery_get_tool(
        &self,
        Parameters(_params): Parameters<DeliveryGetParams>,
    ) -> Result<Json<DeliveryGetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_board_delivery_get")?;
        let settings = self
            .settings_db()?
            .board_delivery()
            .await
            .map_err(SettingsModelToolError::from)?
            .map(Into::into);
        Ok(Json(DeliveryGetOutput {
            found: settings.is_some(),
            settings,
        }))
    }

    #[tool(
        name = "hylla_settings_board_delivery_set",
        description = "Orch-only: declares board delivery exclusions through settings approval. Either a matching state or declared column suppresses delivery without receipts; moving out restores unreceived items. Empty lists exclude nothing."
    )]
    async fn hylla_settings_board_delivery_set_tool(
        &self,
        Parameters(params): Parameters<BoardDeliveryDto>,
    ) -> Result<Json<DeliverySetOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_settings_board_delivery_set")?;
        let db = self.settings_db()?;
        db.board_delivery_set(&params.into())
            .await
            .map_err(SettingsModelToolError::from)?;
        let settings = db
            .require_board_delivery()
            .await
            .map_err(SettingsModelToolError::from)?;
        Ok(Json(DeliverySetOutput {
            settings: settings.into(),
        }))
    }
}
