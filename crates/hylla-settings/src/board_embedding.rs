//! The settings owner supplies a concrete participant, never a SQL callback.

use crate::SettingsDb;
#[cfg(test)]
use crate::{BOARD_SEARCH_KEY, BoardSearchSettings, SettingsError};
pub use hylla_model::BoardEmbeddingIdentity;
use hylla_storage::WorkEmbeddingJobResult;
pub use hylla_storage_sqlite::BoardEmbeddingPublicationError;
use hylla_storage_sqlite::{BoardEmbeddingPublication, BoardEmbeddingSettings};

#[cfg(test)]
#[path = "board_embedding_tests.rs"]
mod tests;

impl SettingsDb {
    /// Retains this settings connection for board header write fencing.
    pub fn board_header_participant(&self) -> hylla_storage_sqlite::BoardHeaderSettings {
        hylla_storage_sqlite::BoardHeaderSettings::new(
            self.conn().publication_seam().clone(),
            self.lock_budget()
                .map(crate::OpenLockBudget::publication_policy),
        )
    }

    pub fn board_embedding_participant(&self) -> BoardEmbeddingSettings {
        BoardEmbeddingSettings::new(
            self.conn().publication_seam().clone(),
            self.lock_budget()
                .map(crate::OpenLockBudget::publication_policy),
        )
    }

    pub async fn board_embedding_identity(
        &self,
    ) -> Result<BoardEmbeddingIdentity, BoardEmbeddingPublicationError> {
        self.board_embedding_participant().capture().await
    }

    pub async fn publish_board_embedding_attempt(
        &self,
        captured: BoardEmbeddingIdentity,
        publication: BoardEmbeddingPublication,
    ) -> Result<
        hylla_sqlite::PairOutcome<WorkEmbeddingJobResult>,
        hylla_sqlite::PairError<BoardEmbeddingPublicationError>,
    > {
        publication
            .publish(self.board_embedding_participant(), captured)
            .await
    }
}
