//! How the board is searched, as one declared `settings` row
//! ([`BOARD_SEARCH_KEY`]).
//!
//! Board embeddings ship OFF: turning them on sends every card's text to an
//! embedding model the user names, so it is their choice, made once and shown
//! to them, never Hylla's. With them off only keyword search is offered.
//! Shipped as seeded, editable data (`seed/board_search.json`).

pub use hylla_config::{BOARD_SEARCH_KEY, BoardSearchChange, BoardSearchSettings};

impl From<hylla_config::BoardSearchError> for SettingsError {
    fn from(error: hylla_config::BoardSearchError) -> Self {
        Self::InvalidBoardSearch {
            field: error.field,
            reason: error.reason,
        }
    }
}

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

const SEED_BOARD_SEARCH: &str = include_str!("../seed/board_search.json");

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

    /// The declaration `change` writes over what is stored now: an omitted
    /// `embed_comments` keeps the stored value, off when no row says it is
    /// on. The raw row is read, so a stored row that no longer validates still
    /// keeps the person's choice through the write that replaces it.
    ///
    /// # Errors
    /// Driver failures reading the stored row.
    pub async fn board_search_over_stored(
        &self,
        change: BoardSearchChange,
    ) -> Result<BoardSearchSettings, SettingsError> {
        let stored = match change.embed_comments {
            Some(_) => false,
            None => self
                .setting_get(BOARD_SEARCH_KEY)
                .await?
                .and_then(|row| row.value.get("embed_comments")?.as_bool())
                .unwrap_or(false),
        };
        Ok(change.over(stored))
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

    /// The row as a build without `embed_comments` declares it.
    #[derive(Debug, serde::Deserialize)]
    #[serde(deny_unknown_fields)]
    #[expect(dead_code, reason = "only whether it parses is read")]
    struct OlderRow {
        embeddings: bool,
        #[serde(default)]
        embedding_model: Option<String>,
        #[serde(default)]
        similarity_threshold: Option<f64>,
        keyword_weight: f64,
        vector_weight: f64,
        #[serde(default)]
        search_deadline_ms: Option<u64>,
    }

    /// Comments are off unless declared: a row without the field reads as
    /// off, and off is never written, so a default row is byte for byte what
    /// a build without the field writes and that build still reads it.
    #[tokio::test]
    async fn embed_comments_is_off_unless_declared_and_off_writes_no_key() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let older = search_deadline_declaration();
        db.setting_set(BOARD_SEARCH_KEY, &older)
            .await
            .expect("a row without the field");
        let read = db.board_search().await.expect("read").expect("row");
        assert!(!read.embed_comments, "absent reads as off");

        let declared = on("embed_board");
        assert_eq!(
            serde_json::to_string(&declared).expect("serialize"),
            r#"{"embeddings":true,"embedding_model":"embed_board","similarity_threshold":0.3,"keyword_weight":1.0,"vector_weight":1.0,"search_deadline_ms":250}"#,
        );
        db.board_search_set(&declared).await.expect("write off");
        let stored = db
            .setting_get(BOARD_SEARCH_KEY)
            .await
            .expect("read")
            .expect("row")
            .value;
        assert!(stored.get("embed_comments").is_none(), "{stored}");
        serde_json::from_value::<OlderRow>(stored).expect("an older build reads a default row");
        let shipped = serde_json::to_value(shipped_board_search().expect("seed")).expect("json");
        assert!(shipped.get("embed_comments").is_none(), "{shipped}");
        serde_json::from_value::<OlderRow>(shipped).expect("an older build reads the shipped row");
    }

    #[tokio::test]
    async fn embed_comments_on_survives_the_settings_roundtrip() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut declared = on("embed_board");
        declared.embed_comments = true;
        db.board_search_set(&declared).await.expect("write on");
        let stored = db
            .setting_get(BOARD_SEARCH_KEY)
            .await
            .expect("read")
            .expect("row")
            .value;
        assert_eq!(stored["embed_comments"], serde_json::json!(true));
        assert_eq!(
            db.board_search().await.expect("read"),
            Some(declared.clone())
        );
        declared.embed_comments = false;
        db.board_search_set(&declared).await.expect("write off");
        assert_eq!(db.board_search().await.expect("read"), Some(declared));
    }

    /// An omitted `embed_comments` keeps the stored value, even from a row
    /// that no longer validates; an explicit one wins; no row is off.
    #[tokio::test]
    async fn a_change_keeps_the_stored_embed_comments_unless_it_names_one() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let change = |flag: Option<bool>| {
            let mut change = BoardSearchChange::from(on("embed_board"));
            change.embed_comments = flag;
            change
        };
        let kept = |db: &SettingsDb| {
            let db = db.clone();
            async move {
                db.board_search_over_stored(change(None))
                    .await
                    .expect("resolve")
                    .embed_comments
            }
        };
        assert!(!kept(&db).await, "no row is off");
        db.setting_set(
            BOARD_SEARCH_KEY,
            &serde_json::json!({"embeddings": true, "embed_comments": true}),
        )
        .await
        .expect("a row that does not validate");
        assert!(kept(&db).await, "kept from the raw row");
        for flag in [false, true] {
            let resolved = db
                .board_search_over_stored(change(Some(flag)))
                .await
                .expect("resolve");
            assert_eq!(resolved.embed_comments, flag);
        }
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
                Err(hylla_config::BoardSearchError {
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
            embed_comments: false,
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
