//! How the board is searched, as one declared `settings` row
//! ([`BOARD_SEARCH_KEY`]).
//!
//! Board embeddings ship OFF: turning them on sends every card's text to an
//! embedding model the user names, so it is their choice, made once and shown
//! to them, never Hylla's. With them off only keyword search is offered.
//! Shipped as seeded, editable data (`seed/board_search.json`).

use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`BoardSearchSettings`].
pub const BOARD_SEARCH_KEY: &str = "board.search";

const SEED_BOARD_SEARCH: &str = include_str!("../seed/board_search.json");

/// What board search may use.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchSettings {
    /// Whether board text is embedded, so vector and mixed search are offered.
    pub embeddings: bool,
    /// The `models.<id>` row whose model embeds the board. Required while
    /// `embeddings` is on: Hylla names no model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_model: Option<String>,
    /// The reciprocal-rank-fusion constant mixed search ranks with: a card at
    /// rank `r` in one list scores `1 / (rrf_k + r)` from it. Larger values
    /// flatten the difference between the top ranks.
    pub rrf_k: NonZeroU32,
}

impl BoardSearchSettings {
    /// The algo id board text embeds through, when embeddings are on.
    #[must_use]
    pub fn embedding_algo(&self) -> Option<&str> {
        if self.embeddings {
            self.embedding_model.as_deref()
        } else {
            None
        }
    }

    /// A declaration from its wire parts, refused as [`validate`](Self::validate)
    /// refuses, and for a zero `rrf_k`.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardSearch`] naming the field.
    pub fn declare(
        embeddings: bool,
        embedding_model: Option<String>,
        rrf_k: u32,
    ) -> Result<Self, SettingsError> {
        let declared = Self {
            embeddings,
            embedding_model,
            rrf_k: NonZeroU32::new(rrf_k).ok_or(SettingsError::InvalidBoardSearch {
                field: "rrf_k",
                reason: "rrf_k must be greater than zero",
            })?,
        };
        declared.validate()?;
        Ok(declared)
    }

    /// Refuses a declaration no search could honour.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardSearch`] naming what is wrong.
    pub fn validate(&self) -> Result<(), SettingsError> {
        let bad = |reason| {
            Err(SettingsError::InvalidBoardSearch {
                field: "embedding_model",
                reason,
            })
        };
        match self.embedding_model.as_deref() {
            None if self.embeddings => {
                bad("embeddings are on but no embedding_model names the model to use")
            }
            Some(model) if model.trim().is_empty() => bad("embedding_model is blank"),
            Some(model)
                if !model
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') =>
            {
                bad("embedding_model must be a models.<id> id: lowercase letters, digits and _")
            }
            _ => Ok(()),
        }
    }
}

/// The shipped declaration, parsed; a malformed seed is a build defect
/// surfaced as a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the shipped seed does not parse.
pub fn shipped_board_search() -> Result<BoardSearchSettings, SettingsError> {
    Ok(serde_json::from_str(SEED_BOARD_SEARCH)?)
}

impl SettingsDb {
    /// Writes the shipped declaration unless it was seeded before, so a
    /// user's edit or removal survives every later open. Returns the count
    /// inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_search(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_search()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_SEARCH_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_SEARCH_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declaration; `None` when the row is absent, which a search that
    /// needs it refuses rather than defaults.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not parse or validate;
    /// driver failures otherwise.
    pub async fn board_search(&self) -> Result<Option<BoardSearchSettings>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_SEARCH_KEY).await? else {
            return Ok(None);
        };
        let corrupt =
            |e: String| SettingsError::CorruptRow(format!("settings `{BOARD_SEARCH_KEY}`: {e}"));
        let parsed: BoardSearchSettings =
            serde_json::from_value(entry.value).map_err(|e| corrupt(e.to_string()))?;
        parsed.validate().map_err(|e| corrupt(e.to_string()))?;
        Ok(Some(parsed))
    }

    /// Declares how the board is searched, replacing any earlier declaration.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardSearch`] before anything is written;
    /// serialization, timestamp, or driver failures.
    pub async fn board_search_set(
        &self,
        declared: &BoardSearchSettings,
    ) -> Result<(), SettingsError> {
        declared.validate()?;
        self.setting_set(BOARD_SEARCH_KEY, &serde_json::to_value(declared)?)
            .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn on(model: &str) -> BoardSearchSettings {
        BoardSearchSettings {
            embeddings: true,
            embedding_model: Some(model.to_owned()),
            rrf_k: NonZeroU32::new(60).expect("non-zero"),
        }
    }

    #[test]
    fn the_shipped_declaration_has_embeddings_off() {
        let shipped = shipped_board_search().expect("seed parses");
        assert!(!shipped.embeddings);
        assert_eq!(shipped.embedding_algo(), None);
        shipped.validate().expect("seed validates");
    }

    #[tokio::test]
    async fn fresh_seed_declares_the_shipped_row_and_reseed_keeps_an_edit() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.board_search().await.expect("read"), None);
        assert_eq!(db.seed_default_board_search().await.expect("seed"), 1);
        assert_eq!(
            db.board_search().await.expect("read"),
            Some(shipped_board_search().expect("seed parses"))
        );
        db.board_search_set(&on("embed_board")).await.expect("edit");
        assert_eq!(db.seed_default_board_search().await.expect("reseed"), 0);
        let read = db.board_search().await.expect("read").expect("row");
        assert_eq!(read.embedding_algo(), Some("embed_board"));
    }

    #[tokio::test]
    async fn embeddings_on_without_a_model_is_refused_before_any_write() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut unnamed = on("x");
        unnamed.embedding_model = None;
        let err = db.board_search_set(&unnamed).await.expect_err("refused");
        assert!(
            matches!(err, SettingsError::InvalidBoardSearch { .. }),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal());
        assert_eq!(
            db.board_search().await.expect("read"),
            None,
            "nothing written"
        );
        for bad in ["", "Embed", "embed-board", "models.embed"] {
            assert!(
                matches!(
                    db.board_search_set(&on(bad)).await,
                    Err(SettingsError::InvalidBoardSearch { .. })
                ),
                "{bad:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_stored_row_that_does_not_validate_is_corrupt_never_defaulted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            BOARD_SEARCH_KEY,
            &serde_json::json!({"embeddings": true, "rrf_k": 60}),
        )
        .await
        .expect("write");
        assert!(matches!(
            db.board_search().await,
            Err(SettingsError::CorruptRow(_))
        ));
        db.setting_set(
            BOARD_SEARCH_KEY,
            &serde_json::json!({"embeddings": false, "rrf_k": 0}),
        )
        .await
        .expect("write");
        assert!(matches!(
            db.board_search().await,
            Err(SettingsError::CorruptRow(_))
        ));
    }

    /// Off with a model named keeps the name, so turning embeddings back on
    /// needs no second answer, and still embeds nothing.
    #[test]
    fn a_named_model_embeds_nothing_while_embeddings_are_off() {
        let mut off = on("embed_board");
        off.embeddings = false;
        off.validate().expect("valid");
        assert_eq!(off.embedding_algo(), None);
    }
}
