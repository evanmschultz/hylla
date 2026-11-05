//! Declared delivery exclusions preserve unreceived items for later restoration.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::{SettingsDb, SettingsError, util};

/// Required declaration key; absence never selects a compiled policy.
pub const BOARD_DELIVERY_KEY: &str = "board.delivery";
const SEED: &str = include_str!("../seed/board_delivery.json");

/// The same independent states used by board search.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardDeliveryState {
    Active,
    Archived,
    Waiting,
}

/// Empty lists exclude nothing; either matching list suppresses delivery.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardDeliverySettings {
    pub skip_states: Vec<BoardDeliveryState>,
    pub skip_columns: Vec<String>,
}

impl BoardDeliverySettings {
    /// Rejects ambiguous declarations before they can replace a valid row.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let invalid = |name: &str, reason: &str| SettingsError::InvalidBoardDeclaration {
            what: "delivery setting",
            name: name.to_owned(),
            reason: reason.to_owned(),
        };
        for (index, state) in self.skip_states.iter().enumerate() {
            if self.skip_states[..index].contains(state) {
                return Err(invalid("skip_states", "states must not repeat"));
            }
        }
        for (index, column) in self.skip_columns.iter().enumerate() {
            if column.is_empty() || column.trim() != column {
                return Err(invalid("skip_columns", "use a declared column id"));
            }
            if self.skip_columns[..index].contains(column) {
                return Err(invalid("skip_columns", "columns must not repeat"));
            }
        }
        Ok(())
    }

    #[must_use]
    pub fn skips(&self, archived: bool, waiting: bool, column: Option<&str>) -> bool {
        self.skip_states.iter().any(|state| match state {
            BoardDeliveryState::Active => !archived,
            BoardDeliveryState::Archived => archived,
            BoardDeliveryState::Waiting => waiting,
        }) || column.is_some_and(|column| self.skip_columns.iter().any(|id| id == column))
    }
}

/// Parses the editable seed; no consumer uses it as a missing-row fallback.
pub fn shipped_board_delivery() -> Result<BoardDeliverySettings, SettingsError> {
    let declared: BoardDeliverySettings = serde_json::from_str(SEED)?;
    declared.validate()?;
    Ok(declared)
}

impl SettingsDb {
    pub async fn seed_default_board_delivery(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_delivery()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_DELIVERY_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_DELIVERY_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        ).await
    }

    async fn validate_delivery_columns(
        &self,
        declared: &BoardDeliverySettings,
    ) -> Result<(), SettingsError> {
        let columns = self.vocab_column_list(None).await?.items;
        for column in &declared.skip_columns {
            if !columns.iter().any(|known| &known.name == column) {
                return Err(SettingsError::UnknownBoardDeclaration {
                    what: "column",
                    name: column.clone(),
                    declared: columns.iter().map(crate::shown_column).collect(),
                });
            }
        }
        Ok(())
    }

    pub async fn board_delivery(&self) -> Result<Option<BoardDeliverySettings>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_DELIVERY_KEY).await? else {
            return Ok(None);
        };
        let corrupt = |reason| {
            SettingsError::CorruptRow(format!("settings `{BOARD_DELIVERY_KEY}`: {reason}"))
        };
        let declared: BoardDeliverySettings =
            serde_json::from_value(entry.value).map_err(|error| corrupt(error.to_string()))?;
        declared
            .validate()
            .map_err(|error| corrupt(error.to_string()))?;
        self.validate_delivery_columns(&declared).await?;
        Ok(Some(declared))
    }

    pub async fn require_board_delivery(&self) -> Result<BoardDeliverySettings, SettingsError> {
        self.board_delivery()
            .await?
            .ok_or(SettingsError::Undeclared {
                key: BOARD_DELIVERY_KEY,
                what: "board delivery exclusions",
            })
    }

    pub async fn board_delivery_set(
        &self,
        declared: &BoardDeliverySettings,
    ) -> Result<(), SettingsError> {
        declared.validate()?;
        self.validate_delivery_columns(declared).await?;
        self.setting_set(BOARD_DELIVERY_KEY, &serde_json::to_value(declared)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn delivery_policy_is_required_and_seed_preserves_edits_and_deletion() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(matches!(
            db.require_board_delivery().await,
            Err(SettingsError::Undeclared { .. })
        ));
        assert_eq!(db.seed_default_board_delivery().await.expect("seed"), 1);
        let shipped = db.require_board_delivery().await.expect("declared");
        assert_eq!(shipped.skip_states, vec![BoardDeliveryState::Archived]);
        assert!(shipped.skip_columns.is_empty());
        let allow = BoardDeliverySettings {
            skip_states: vec![],
            skip_columns: vec![],
        };
        db.board_delivery_set(&allow).await.expect("allow all");
        assert_eq!(db.seed_default_board_delivery().await.expect("reseed"), 0);
        assert_eq!(db.require_board_delivery().await.expect("edited"), allow);
        db.setting_delete(BOARD_DELIVERY_KEY).await.expect("delete");
        assert_eq!(
            db.seed_default_board_delivery()
                .await
                .expect("reseed deletion"),
            0
        );
        assert!(matches!(
            db.require_board_delivery().await,
            Err(SettingsError::Undeclared { .. })
        ));
    }

    #[tokio::test]
    async fn delivery_policy_refuses_unknown_columns_and_duplicate_states_without_writing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let good = shipped_board_delivery().expect("seed");
        db.board_delivery_set(&good).await.expect("control");
        for bad in [
            BoardDeliverySettings {
                skip_columns: vec!["missing-delivery-column".into()],
                ..good.clone()
            },
            BoardDeliverySettings {
                skip_states: vec![BoardDeliveryState::Archived, BoardDeliveryState::Archived],
                ..good.clone()
            },
        ] {
            assert!(db.board_delivery_set(&bad).await.is_err());
            assert_eq!(db.require_board_delivery().await.expect("unchanged"), good);
        }
        for bad in [
            serde_json::json!({"skip_states":["missing"],"skip_columns":[]}),
            serde_json::json!({"skip_states":[],"skip_columns":[],"extra":true}),
            serde_json::json!({"skip_states":[]}),
        ] {
            assert!(serde_json::from_value::<BoardDeliverySettings>(bad).is_err());
        }
    }

    #[test]
    fn delivery_policy_column_ids_reject_blank_and_surrounding_space() {
        for column in ["", " ", " done", "done "] {
            let policy = BoardDeliverySettings {
                skip_states: vec![],
                skip_columns: vec![column.to_owned()],
            };
            assert!(policy.validate().is_err(), "invalid column {column:?}");
        }
        let valid = BoardDeliverySettings {
            skip_states: vec![],
            skip_columns: vec!["done".to_owned()],
        };
        assert!(valid.validate().is_ok());
    }

    #[test]
    fn delivery_policy_active_is_the_inverse_of_archived() {
        let policy = BoardDeliverySettings {
            skip_states: vec![BoardDeliveryState::Active],
            skip_columns: vec![],
        };
        assert!(policy.skips(false, false, None));
        assert!(policy.skips(false, true, None));
        assert!(!policy.skips(true, false, None));
        assert!(!policy.skips(true, true, None));
    }

    #[test]
    fn delivery_policy_matches_independent_states_or_columns() {
        let policy = BoardDeliverySettings {
            skip_states: vec![BoardDeliveryState::Waiting],
            skip_columns: vec!["done".into()],
        };
        assert!(policy.skips(false, true, Some("backlog")));
        assert!(policy.skips(true, true, Some("backlog")));
        assert!(policy.skips(false, false, Some("done")));
        assert!(!policy.skips(true, false, Some("backlog")));
    }
}
