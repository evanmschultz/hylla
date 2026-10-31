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
    /// The least cosine similarity, from -1 to 1, a card must reach for a
    /// search by meaning to return it, declared for `embedding_model`: each
    /// model scores on its own scale, so Hylla holds no number of its own.
    /// Required while `embeddings` is on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub similarity_threshold: Option<f64>,
    /// How much the keyword ranking counts in a mixed search, from 0 to 1. The
    /// corpus query's fusion stage takes it as its keyword leg weight.
    pub keyword_weight: f64,
    /// How much the meaning ranking counts in a mixed search, from 0 to 1.
    pub vector_weight: f64,
    /// The declared search deadline in milliseconds. An absent value decodes
    /// so a legacy row can be inspected, but is not a valid declaration.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_deadline_ms: Option<u64>,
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

    /// The model board text embeds through and the similarity threshold
    /// declared for it, when embeddings are on.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardSearch`] as [`validate`](Self::validate).
    pub fn embedding(&self) -> Result<Option<(&str, f64)>, SettingsError> {
        self.validate()?;
        Ok(self.embedding_algo().zip(self.similarity_threshold))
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
        let bad = |field, reason| Err(SettingsError::InvalidBoardSearch { field, reason });
        match self.search_deadline_ms {
            None => {
                return bad(
                    "search_deadline_ms",
                    "search_deadline_ms is required; declare a positive duration in milliseconds",
                );
            }
            Some(0) => {
                return bad(
                    "search_deadline_ms",
                    "search_deadline_ms must be greater than 0",
                );
            }
            Some(_) => {}
        }
        match self.embedding_model.as_deref() {
            None if self.embeddings => {
                return bad(
                    "embedding_model",
                    "embeddings are on but no embedding_model names the model to use",
                );
            }
            Some(model) if model.trim().is_empty() => {
                return bad("embedding_model", "embedding_model is blank");
            }
            Some(model)
                if !model
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_') =>
            {
                return bad(
                    "embedding_model",
                    "embedding_model must be a models.<id> id: lowercase letters, digits and _",
                );
            }
            _ => {}
        }
        match self.similarity_threshold {
            None if self.embeddings => bad(
                "similarity_threshold",
                "embeddings are on but no similarity_threshold says how near in meaning a card must be for this model",
            ),
            Some(t) if !(-1.0..=1.0).contains(&t) => bad(
                "similarity_threshold",
                "similarity_threshold is a number from -1.0 to 1.0",
            ),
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
    /// [`SettingsError::UnreadableBoardSearch`] for a row that does not parse
    /// or validate; driver failures otherwise.
    pub async fn board_search(&self) -> Result<Option<BoardSearchSettings>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_SEARCH_KEY).await? else {
            return Ok(None);
        };
        let unreadable = |e: String| SettingsError::UnreadableBoardSearch { reason: e };
        let parsed: BoardSearchSettings =
            serde_json::from_value(entry.value).map_err(|e| unreadable(e.to_string()))?;
        parsed.validate().map_err(|e| unreadable(e.to_string()))?;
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

impl crate::SettingsChangeSet {
    /// The board search declaration this change set writes, when it writes
    /// one, so whoever applies it can make ready what that declaration needs
    /// first. `None` when it leaves the declaration alone or removes it.
    ///
    /// # Errors
    /// [`SettingsError::UnreadableBoardSearch`] for a written value that does
    /// not parse or validate.
    pub fn board_search_written(&self) -> Result<Option<BoardSearchSettings>, SettingsError> {
        let unreadable = |e: String| SettingsError::UnreadableBoardSearch { reason: e };
        for row in &self.rows {
            let names_it = row.table == "settings"
                && row.key.get("key") == Some(&crate::SqlValue::Text(BOARD_SEARCH_KEY.to_owned()));
            if !names_it {
                continue;
            }
            let Some(after) = &row.after else {
                return Ok(None);
            };
            let Some(crate::SqlValue::Text(value)) = after.get("value") else {
                return Err(unreadable("the written row holds no text value".to_owned()));
            };
            let parsed: BoardSearchSettings =
                serde_json::from_str(value).map_err(|e| unreadable(e.to_string()))?;
            parsed.validate().map_err(|e| unreadable(e.to_string()))?;
            return Ok(Some(parsed));
        }
        Ok(None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn search_deadline_declaration() -> serde_json::Value {
        serde_json::json!({
            "embeddings": true,
            "embedding_model": "embed_board",
            "similarity_threshold": 0.3,
            "keyword_weight": 0.75,
            "vector_weight": 0.25,
            "search_deadline_ms": 250
        })
    }

    #[tokio::test]
    async fn a_declared_search_deadline_survives_the_settings_roundtrip() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let value = search_deadline_declaration();
        let declared: BoardSearchSettings =
            serde_json::from_value(value.clone()).expect("positive deadline decodes");
        declared.validate().expect("positive deadline validates");
        db.board_search_set(&declared).await.expect("write");
        assert_eq!(
            db.setting_get(BOARD_SEARCH_KEY)
                .await
                .expect("read stored JSON")
                .expect("row")
                .value,
            value,
            "the deadline and all other declared fields survive the write"
        );
        let read = db
            .board_search()
            .await
            .expect("read declaration")
            .expect("row");
        assert_eq!(serde_json::to_value(read).expect("serialize"), value);
    }

    #[tokio::test]
    async fn a_zero_search_deadline_is_refused_before_replacing_a_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut value = search_deadline_declaration();
        db.setting_set(BOARD_SEARCH_KEY, &value)
            .await
            .expect("existing row");
        let before = db.setting_get(BOARD_SEARCH_KEY).await.expect("read");
        value["search_deadline_ms"] = serde_json::json!(0);
        let declared: BoardSearchSettings =
            serde_json::from_value(value).expect("zero decodes for explicit validation");
        let err = db
            .board_search_set(&declared)
            .await
            .expect_err("zero refused");
        assert!(
            matches!(
                err,
                SettingsError::InvalidBoardSearch {
                    field: "search_deadline_ms",
                    ..
                }
            ),
            "{err:?}"
        );
        assert_eq!(
            db.setting_get(BOARD_SEARCH_KEY).await.expect("read"),
            before
        );
    }

    #[tokio::test]
    async fn a_wrong_type_search_deadline_is_refused_before_replacing_a_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut value = search_deadline_declaration();
        db.setting_set(BOARD_SEARCH_KEY, &value)
            .await
            .expect("existing row");
        let before = db.setting_get(BOARD_SEARCH_KEY).await.expect("read");
        value["search_deadline_ms"] = serde_json::json!("250");
        let result = match serde_json::from_value::<BoardSearchSettings>(value) {
            Ok(declared) => db.board_search_set(&declared).await,
            Err(err) => Err(SettingsError::Json(err)),
        };
        assert!(result.is_err(), "a string is not a declared duration");
        assert_eq!(
            db.setting_get(BOARD_SEARCH_KEY).await.expect("read"),
            before
        );
    }

    #[tokio::test]
    async fn a_missing_search_deadline_decodes_but_cannot_be_written_as_valid() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut value = search_deadline_declaration();
        value
            .as_object_mut()
            .expect("object")
            .remove("search_deadline_ms");
        let declared: BoardSearchSettings =
            serde_json::from_value(value).expect("legacy declaration decodes without a fallback");
        assert!(
            matches!(
                declared.validate(),
                Err(SettingsError::InvalidBoardSearch {
                    field: "search_deadline_ms",
                    ..
                })
            ),
            "an absent deadline requires a declaration, never an implicit default"
        );
        assert!(matches!(
            db.board_search_set(&declared).await,
            Err(SettingsError::InvalidBoardSearch {
                field: "search_deadline_ms",
                ..
            })
        ));
        assert_eq!(db.setting_get(BOARD_SEARCH_KEY).await.expect("read"), None);
    }

    #[tokio::test]
    async fn a_stored_missing_search_deadline_is_unreadable_without_mutation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut value = search_deadline_declaration();
        value
            .as_object_mut()
            .expect("object")
            .remove("search_deadline_ms");
        db.setting_set(BOARD_SEARCH_KEY, &value)
            .await
            .expect("existing row");
        let before = db.setting_get(BOARD_SEARCH_KEY).await.expect("read");
        assert!(matches!(
            db.board_search().await,
            Err(SettingsError::UnreadableBoardSearch { .. })
        ));
        assert_eq!(
            db.setting_get(BOARD_SEARCH_KEY).await.expect("read"),
            before
        );
    }

    #[tokio::test]
    async fn a_change_set_names_the_board_search_it_writes_and_nothing_else() {
        let db = SettingsDb::open_in_memory().await.unwrap();
        let copy = db.scratch_copy().await.unwrap();
        copy.db()
            .setting_set("board.other", &serde_json::json!(1))
            .await
            .unwrap();
        assert_eq!(
            copy.changes()
                .await
                .unwrap()
                .board_search_written()
                .unwrap(),
            None
        );
        copy.db()
            .board_search_set(&on("embed_board"))
            .await
            .unwrap();
        assert_eq!(
            copy.changes()
                .await
                .unwrap()
                .board_search_written()
                .unwrap(),
            Some(on("embed_board"))
        );
    }

    fn on(model: &str) -> BoardSearchSettings {
        BoardSearchSettings {
            embeddings: true,
            embedding_model: Some(model.to_owned()),
            similarity_threshold: Some(0.3),
            keyword_weight: 1.0,
            vector_weight: 1.0,
            // A fixture value, not a shipped deadline policy.
            search_deadline_ms: Some(250),
        }
    }

    /// Each model scores on its own scale, so meaning search with no
    /// threshold declared for the model is refused, as is a number no cosine
    /// similarity can be; off needs none.
    #[tokio::test]
    async fn embeddings_on_need_a_similarity_threshold_a_cosine_can_reach() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for bad in [None, Some(1.01), Some(-1.5), Some(f64::NAN)] {
            let mut declared = on("embed_board");
            declared.similarity_threshold = bad;
            let err = db.board_search_set(&declared).await.expect_err("refused");
            assert!(
                matches!(
                    err,
                    SettingsError::InvalidBoardSearch {
                        field: "similarity_threshold",
                        ..
                    }
                ),
                "{bad:?}: {err:?}"
            );
            assert_eq!(db.board_search().await.expect("read"), None, "{bad:?}");
        }
        for edge in [-1.0, 0.0, 1.0] {
            let mut declared = on("embed_board");
            declared.similarity_threshold = Some(edge);
            db.board_search_set(&declared).await.expect("in range");
            assert_eq!(
                declared.embedding().expect("valid"),
                Some(("embed_board", edge))
            );
        }
        let mut off = on("embed_board");
        off.embeddings = false;
        off.similarity_threshold = None;
        db.board_search_set(&off).await.expect("off needs none");
        assert_eq!(off.embedding().expect("valid"), None);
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
    async fn a_stored_row_that_does_not_validate_is_unreadable_never_defaulted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.setting_set(
            BOARD_SEARCH_KEY,
            &serde_json::json!({"embeddings": true, "keyword_weight": 1.0, "vector_weight": 1.0}),
        )
        .await
        .expect("write");
        assert!(matches!(
            db.board_search().await,
            Err(SettingsError::UnreadableBoardSearch { .. })
        ));
        // A model named but no threshold for it is as unusable.
        db.setting_set(
            BOARD_SEARCH_KEY,
            &serde_json::json!({"embeddings": true, "embedding_model": "embed_board", "keyword_weight": 1.0, "vector_weight": 1.0}),
        )
        .await
        .expect("write");
        assert!(matches!(
            db.board_search().await,
            Err(SettingsError::UnreadableBoardSearch { .. })
        ));
        for (keyword, vector) in [(0.0, 0.0), (1.5, 1.0), (1.0, -0.1)] {
            db.setting_set(
                BOARD_SEARCH_KEY,
                &serde_json::json!({"embeddings": false, "keyword_weight": keyword, "vector_weight": vector}),
            )
            .await
            .expect("write");
            assert!(
                matches!(
                    db.board_search().await,
                    Err(SettingsError::UnreadableBoardSearch { .. })
                ),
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
