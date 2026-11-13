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
