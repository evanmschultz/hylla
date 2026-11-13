//! Shared board declaration and validation, independent of the settings store.

use hylla_model::UnitWeight;
use serde::{Deserialize, Serialize};

pub const BOARD_SEARCH_KEY: &str = "board.search";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchSettings {
    pub embeddings: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedding_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub similarity_threshold: Option<f64>,
    pub keyword_weight: f64,
    pub vector_weight: f64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub search_deadline_ms: Option<u64>,
    /// Whether comments are embedded for meaning search. Off by default, so
    /// only cards, questions, answers and outcomes are sent to the model; off
    /// is never written, so a default row reads the same to an older build.
    #[serde(default, skip_serializing_if = "is_false")]
    pub embed_comments: bool,
}

fn is_false(value: &bool) -> bool {
    !*value
}

/// A write of the whole [`BoardSearchSettings`] row as a caller asks for it.
/// Every field means what it does on the row, except that an omitted
/// `embed_comments` keeps what the stored row holds: sending comment text to
/// the model is the person's choice, and a write that changes another field
/// must not turn it off unasked.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardSearchChange {
    pub embeddings: bool,
    #[serde(default)]
    pub embedding_model: Option<String>,
    #[serde(default)]
    pub similarity_threshold: Option<f64>,
    pub keyword_weight: f64,
    pub vector_weight: f64,
    #[serde(default)]
    pub search_deadline_ms: Option<u64>,
    /// `None` keeps the stored value.
    #[serde(default)]
    pub embed_comments: Option<bool>,
}

impl BoardSearchChange {
    /// The row this change writes over a stored row whose `embed_comments`
    /// is `stored_embed_comments` (off when nothing is stored).
    #[must_use]
    pub fn over(self, stored_embed_comments: bool) -> BoardSearchSettings {
        BoardSearchSettings {
            embeddings: self.embeddings,
            embedding_model: self.embedding_model,
            similarity_threshold: self.similarity_threshold,
            keyword_weight: self.keyword_weight,
            vector_weight: self.vector_weight,
            search_deadline_ms: self.search_deadline_ms,
            embed_comments: self.embed_comments.unwrap_or(stored_embed_comments),
        }
    }
}

/// A whole row asks for every field, `embed_comments` included.
impl From<BoardSearchSettings> for BoardSearchChange {
    fn from(row: BoardSearchSettings) -> Self {
        Self {
            embeddings: row.embeddings,
            embedding_model: row.embedding_model,
            similarity_threshold: row.similarity_threshold,
            keyword_weight: row.keyword_weight,
            vector_weight: row.vector_weight,
            search_deadline_ms: row.search_deadline_ms,
            embed_comments: Some(row.embed_comments),
        }
    }
}

#[derive(Debug, thiserror::Error)]
#[error("board search setting refused: {reason}")]
pub struct BoardSearchError {
    pub field: &'static str,
    pub reason: &'static str,
}

impl BoardSearchSettings {
    pub fn embedding_algo(&self) -> Option<&str> {
        if self.embeddings {
            self.embedding_model.as_deref()
        } else {
            None
        }
    }

    pub fn embedding(&self) -> Result<Option<(&str, f64)>, BoardSearchError> {
        self.validate()?;
        Ok(self.embedding_algo().zip(self.similarity_threshold))
    }

    pub fn mixed_weights(&self) -> Result<(UnitWeight, UnitWeight), BoardSearchError> {
        let unit = |field, value| {
            UnitWeight::new(value).map_err(|_| BoardSearchError {
                field,
                reason: "a weight is a number from 0.0 to 1.0",
            })
        };
        let keyword = unit("keyword_weight", self.keyword_weight)?;
        let vector = unit("vector_weight", self.vector_weight)?;
        if keyword.get() <= 0.0 && vector.get() <= 0.0 {
            return Err(BoardSearchError {
                field: "keyword_weight",
                reason: "keyword_weight and vector_weight are both 0, so mixed search could rank nothing",
            });
        }
        Ok((keyword, vector))
    }

    pub fn validate(&self) -> Result<(), BoardSearchError> {
        self.mixed_weights()?;
        let bad = |field, reason| Err(BoardSearchError { field, reason });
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
