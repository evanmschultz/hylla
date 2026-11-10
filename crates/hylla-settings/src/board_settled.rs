//! Which board columns settle a card's work: a link to a card in one of them, or to an
//! archived card, may be dropped by an edit that resends a card's links. A link to any other
//! card is kept unless the edit names it to go.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::{SettingsDb, SettingsError, util};

/// Required declaration key; absence never selects a compiled list.
pub const BOARD_SETTLED_KEY: &str = "board.settled";
const SEED: &str = include_str!("../seed/board_settled.json");

/// The columns whose cards are settled. A name the board does not declare never matches a
/// card, so it settles nothing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSettled {
    pub settled_columns: Vec<String>,
}

impl BoardSettled {
    /// Rejects a list that cannot name a column once.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardDeclaration`] for a blank, padded or repeated name.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let invalid = |reason: &str| SettingsError::InvalidBoardDeclaration {
            what: "settled columns",
            name: "settled_columns".to_owned(),
            reason: reason.to_owned(),
        };
        for (index, column) in self.settled_columns.iter().enumerate() {
            if column.is_empty() || column.trim() != column {
                return Err(invalid("use a declared column id"));
            }
            if self.settled_columns[..index].contains(column) {
                return Err(invalid("columns must not repeat"));
            }
        }
        Ok(())
    }

    /// Whether a card in `column`, archived or not, is settled.
    #[must_use]
    pub fn settles(&self, archived: bool, column: Option<&str>) -> bool {
        archived || column.is_some_and(|c| self.settled_columns.iter().any(|s| s == c))
    }
}

/// Parses the editable seed; no consumer uses it as a missing-row fallback.
///
/// # Errors
/// A seed that does not parse or validate.
pub fn shipped_board_settled() -> Result<BoardSettled, SettingsError> {
    let declared: BoardSettled = serde_json::from_str(SEED)?;
    declared.validate()?;
    Ok(declared)
}

impl SettingsDb {
    /// Stores the shipped row unless one is there; a user's edit or removal stands.
    ///
    /// # Errors
    /// A seed that does not parse, or storage failure.
    pub async fn seed_default_board_settled(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_settled()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3) ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_SETTLED_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_SETTLED_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared settled columns, or `None` when no row is stored.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a stored row that does not parse or validate.
    pub async fn board_settled(&self) -> Result<Option<BoardSettled>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_SETTLED_KEY).await? else {
            return Ok(None);
        };
        let corrupt =
            |reason| SettingsError::CorruptRow(format!("settings `{BOARD_SETTLED_KEY}`: {reason}"));
        let declared: BoardSettled =
            serde_json::from_value(entry.value).map_err(|error| corrupt(error.to_string()))?;
        declared
            .validate()
            .map_err(|error| corrupt(error.to_string()))?;
        Ok(Some(declared))
    }

    /// As [`board_settled`](Self::board_settled), refusing a board that declares none.
    ///
    /// # Errors
    /// [`SettingsError::Undeclared`] when no row is stored, or as
    /// [`board_settled`](Self::board_settled).
    pub async fn require_board_settled(&self) -> Result<BoardSettled, SettingsError> {
        self.board_settled()
            .await?
            .ok_or(SettingsError::Undeclared {
                key: BOARD_SETTLED_KEY,
                what: "which columns settle a card",
            })
    }

    /// Replaces the row whole, once it passes the check its reader makes.
    ///
    /// # Errors
    /// As [`BoardSettled::validate`], or storage failure.
    pub async fn board_settled_set(&self, declared: &BoardSettled) -> Result<(), SettingsError> {
        declared.validate()?;
        self.setting_set(BOARD_SETTLED_KEY, &serde_json::to_value(declared)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn settled_columns_are_required_and_the_seed_keeps_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(matches!(
            db.require_board_settled().await,
            Err(SettingsError::Undeclared { .. })
        ));
        assert_eq!(db.seed_default_board_settled().await.expect("seed"), 1);
        let shipped = db.require_board_settled().await.expect("declared");
        assert_eq!(shipped.settled_columns, vec!["done", "deferred"]);
        let edited = BoardSettled {
            settled_columns: vec!["shipped".into()],
        };
        db.board_settled_set(&edited).await.expect("edit");
        assert_eq!(db.seed_default_board_settled().await.expect("reseed"), 0);
        assert_eq!(db.require_board_settled().await.expect("edited"), edited);
    }

    #[test]
    fn settled_columns_refuse_blank_and_repeated_names() {
        for columns in [vec![""], vec![" done"], vec!["done", "done"]] {
            let declared = BoardSettled {
                settled_columns: columns.iter().map(|c| (*c).to_owned()).collect(),
            };
            assert!(declared.validate().is_err(), "{columns:?}");
        }
    }

    #[test]
    fn an_archived_card_is_settled_in_any_column() {
        let declared = shipped_board_settled().expect("seed");
        assert!(declared.settles(true, Some("backlog")));
        assert!(declared.settles(false, Some("done")));
        assert!(!declared.settles(false, Some("backlog")));
        assert!(!declared.settles(false, None));
    }
}
