//! How the board is searched, as one declared `settings` row
//! ([`BOARD_SEARCH_KEY`]).
//!
//! Board embeddings ship OFF: turning them on sends every card's text to an
//! embedding model the user names, so it is their choice, made once and shown
//! to them, never Hylla's. With them off only keyword search is offered.
//! Shipped as seeded, editable data (`seed/board_search.json`).

use hylla_model::UnitWeight;
use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`BoardSearchSettings`].
pub const BOARD_SEARCH_KEY: &str = "board.search";

const SEED_BOARD_SEARCH: &str = include_str!("../seed/board_search.json");

/// What board search may use.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchSettings {
    /// Whether board text is embedded, so vector and mixed search are offered.
    pub embeddings: bool,
    /// The `models.<id>` row whose model embeds the board. Required while
    /// `embeddings` is on: Hylla names no model.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_model: Option<String>,
    /// How much the keyword ranking counts in a mixed search, from 0 to 1. The
    /// corpus query's fusion stage takes it as its keyword leg weight.
    pub keyword_weight: f64,
    /// How much the meaning ranking counts in a mixed search, from 0 to 1.
    pub vector_weight: f64,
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

    /// Mixed search's keyword and vector leg weights, as the fusion stage
    /// takes them.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardSearch`] as [`validate`](Self::validate).
    pub fn mixed_weights(&self) -> Result<(UnitWeight, UnitWeight), SettingsError> {
        let unit = |field, value: f64| {
            UnitWeight::new(value).map_err(|_| SettingsError::InvalidBoardSearch {
                field,
                reason: "a weight is a number from 0.0 to 1.0",
            })
        };
        let keyword = unit("keyword_weight", self.keyword_weight)?;
        let vector = unit("vector_weight", self.vector_weight)?;
        if keyword.get() <= 0.0 && vector.get() <= 0.0 {
            return Err(SettingsError::InvalidBoardSearch {
                field: "keyword_weight",
                reason: "keyword_weight and vector_weight are both 0, so mixed search could rank nothing",
            });
        }
        Ok((keyword, vector))
    }

    /// Refuses a declaration no search could honour.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardSearch`] naming what is wrong.
    pub fn validate(&self) -> Result<(), SettingsError> {
        self.mixed_weights()?;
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
            keyword_weight: 1.0,
            vector_weight: 1.0,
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
            &serde_json::json!({"embeddings": true, "keyword_weight": 1.0, "vector_weight": 1.0}),
        )
        .await
        .expect("write");
        assert!(matches!(
            db.board_search().await,
            Err(SettingsError::CorruptRow(_))
        ));
        for (keyword, vector) in [(0.0, 0.0), (1.5, 1.0), (1.0, -0.1)] {
            db.setting_set(
                BOARD_SEARCH_KEY,
                &serde_json::json!({"embeddings": false, "keyword_weight": keyword, "vector_weight": vector}),
            )
            .await
            .expect("write");
            assert!(
                matches!(db.board_search().await, Err(SettingsError::CorruptRow(_))),
                "{keyword} {vector}"
            );
        }
    }

    /// Mixed search weighs its two rankings as the corpus query does: each
    /// weight from 0 to 1, and not both 0.
    #[tokio::test]
    async fn a_weight_outside_zero_to_one_or_both_zero_is_refused_naming_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (keyword, vector, field) in [
            (1.5, 1.0, "keyword_weight"),
            (1.0, -0.5, "vector_weight"),
            (0.0, 0.0, "keyword_weight"),
        ] {
            let mut declared = on("embed_board");
            declared.keyword_weight = keyword;
            declared.vector_weight = vector;
            let err = db.board_search_set(&declared).await.expect_err("refused");
            assert!(
                matches!(err, SettingsError::InvalidBoardSearch { field: f, .. } if f == field),
                "{err:?}"
            );
        }
        let mut keyword_only = on("embed_board");
        keyword_only.vector_weight = 0.0;
        db.board_search_set(&keyword_only)
            .await
            .expect("one leg may weigh 0");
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
