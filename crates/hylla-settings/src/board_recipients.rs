//! Who an item the person writes on the board goes to when they pick no one
//! else, as one declared `settings` row ([`BOARD_RECIPIENTS_KEY`]).
//!
//! Shipped as seeded, editable data (`seed/board_recipients.json`), never a
//! compiled name: who receives the person's words is the user's to declare.
//! The composer starts from this list, and every board write checks the names
//! it is given against it.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`BoardRecipients`]. Not `board.channel.author`:
/// that key is retired, and a serve names its own author on its command line.
pub const BOARD_RECIPIENTS_KEY: &str = "board.recipients";

const SEED_BOARD_RECIPIENTS: &str = include_str!("../seed/board_recipients.json");

/// The default recipients of what the person writes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardRecipients {
    /// The names a new card, comment or answer is addressed to unless the
    /// person picks otherwise. Never empty: an item addressed to no one
    /// reaches no one.
    pub default: Vec<String>,
}

impl BoardRecipients {
    /// Refuses a list that would address no one, or a name a reader could not
    /// tell apart from another.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardRecipients`] saying which.
    pub fn check(&self) -> Result<(), SettingsError> {
        if self.default.is_empty() {
            return Err(SettingsError::InvalidBoardRecipients {
                reason: "`default` is empty, so what the person writes would reach no one"
                    .to_owned(),
            });
        }
        if let Some(refused) = hylla_config::recipient_refusal(&self.default) {
            return Err(SettingsError::InvalidBoardRecipients {
                reason: format!("{:?}: {}", refused.name, refused.reason),
            });
        }
        Ok(())
    }
}

/// The shipped default recipients, parsed and checked; a malformed seed is a
/// build defect surfaced as a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the seed does not parse;
/// [`SettingsError::InvalidBoardRecipients`] when it would be refused.
pub fn shipped_board_recipients() -> Result<BoardRecipients, SettingsError> {
    let shipped: BoardRecipients = serde_json::from_str(SEED_BOARD_RECIPIENTS)?;
    shipped.check()?;
    Ok(shipped)
}

impl SettingsDb {
    /// Writes the shipped default recipients unless they were seeded before,
    /// so a user's edit or removal survives every later open. Returns the
    /// count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_recipients(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_recipients()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_RECIPIENTS_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_RECIPIENTS_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared default recipients; `None` when the row is absent, which
    /// leaves the person to pick every recipient themself.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that is not a complete
    /// [`BoardRecipients`] or that [`BoardRecipients::check`] refuses; driver
    /// failures otherwise.
    pub async fn board_recipients(&self) -> Result<Option<BoardRecipients>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_RECIPIENTS_KEY).await? else {
            return Ok(None);
        };
        let corrupt = |e: &dyn std::fmt::Display| {
            SettingsError::CorruptRow(format!("settings `{BOARD_RECIPIENTS_KEY}`: {e}"))
        };
        let declared: BoardRecipients =
            serde_json::from_value(entry.value).map_err(|e| corrupt(&e))?;
        declared.check().map_err(|e| corrupt(&e))?;
        Ok(Some(declared))
    }

    /// Declares the default recipients, replacing any earlier declaration.
    /// A refused list writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardRecipients`], serialization, timestamp, or
    /// driver failures.
    pub async fn board_recipients_set(
        &self,
        recipients: &BoardRecipients,
    ) -> Result<(), SettingsError> {
        recipients.check()?;
        self.setting_set(BOARD_RECIPIENTS_KEY, &serde_json::to_value(recipients)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn names(list: &[&str]) -> BoardRecipients {
        BoardRecipients {
            default: list.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    #[tokio::test]
    async fn fresh_seed_declares_the_shipped_list_and_reseed_keeps_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_recipients().await.expect("read"), None);
        assert_eq!(db.seed_default_board_recipients().await.expect("seed"), 1);
        let shipped = shipped_board_recipients().expect("seed parses");
        assert!(!shipped.default.is_empty());
        assert_eq!(db.board_recipients().await.expect("read"), Some(shipped));
        let edited = names(&["planner", "builder"]);
        db.board_recipients_set(&edited).await.expect("edit");
        db.seed_default_board_recipients().await.expect("reseed");
        assert_eq!(db.board_recipients().await.expect("read"), Some(edited));
    }

    /// An empty list, or a blank, padded or repeated name, is refused before
    /// anything is written, and the same row stored behind the setter's back
    /// reads as corrupt rather than as a list nobody could have meant.
    #[tokio::test]
    async fn a_list_that_reaches_no_one_or_names_no_one_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_recipients().await.expect("seed");
        let before = db.board_recipients().await.expect("read");
        for bad in [
            names(&[]),
            names(&[""]),
            names(&["  "]),
            names(&[" orchestrator"]),
            names(&["a", "a"]),
        ] {
            let e = db.board_recipients_set(&bad).await.expect_err("refused");
            assert!(
                matches!(e, SettingsError::InvalidBoardRecipients { .. }),
                "{bad:?}: {e:?}"
            );
            assert_eq!(
                db.board_recipients().await.expect("read"),
                before,
                "{bad:?}"
            );

            db.setting_set(
                BOARD_RECIPIENTS_KEY,
                &serde_json::to_value(&bad).expect("json"),
            )
            .await
            .expect("raw write");
            let e = db.board_recipients().await.expect_err("corrupt");
            assert!(matches!(e, SettingsError::CorruptRow(_)), "{bad:?}: {e:?}");
            let shipped = before.as_ref().expect("seeded");
            db.board_recipients_set(shipped).await.expect("restore");
        }
        db.setting_set(
            BOARD_RECIPIENTS_KEY,
            &serde_json::json!({"default": ["a"], "x": 1}),
        )
        .await
        .expect("raw write");
        assert!(matches!(
            db.board_recipients().await,
            Err(SettingsError::CorruptRow(_))
        ));
    }
}
