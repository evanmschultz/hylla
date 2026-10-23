//! A search row can omit costly detail without changing the ranking.

use serde::{Deserialize, Serialize};

/// A field accepted by every board search surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum BoardSearchField {
    /// The card key.
    CardId,
    /// The version-independent node id.
    NodeId,
    /// Board card or run step.
    Kind,
    /// Card title.
    Title,
    /// Column at the pinned write.
    Column,
    /// All states at the pinned write.
    States,
    /// Ranking score.
    Score,
    /// Text matches, requested explicitly.
    Reasons,
    /// Latest card or thread activity at the pinned write.
    UpdatedSeq,
}

impl BoardSearchField {
    pub(crate) fn row_name(self) -> &'static str {
        match self {
            Self::CardId => "key",
            Self::NodeId => "id",
            Self::Kind => "kind",
            Self::Title => "title",
            Self::Column => "column",
            Self::States => "states",
            Self::Score => "score",
            Self::Reasons => "reasons",
            Self::UpdatedSeq => "updated_seq",
        }
    }
}
