//! Concrete settings participant keeps the original connection, including memory stores.

use crate::SqliteError;
use hylla_model::BoardEmbeddingIdentity;
use rusqlite::OptionalExtension;

#[derive(Debug, thiserror::Error)]
pub enum BoardEmbeddingPublicationError {
    #[error(transparent)]
    Connection(#[from] hylla_sqlite::Fault),
    #[error(transparent)]
    Storage(#[from] SqliteError),
    #[error(transparent)]
    Config(#[from] hylla_config::ConfigError),
    #[error(transparent)]
    Declaration(#[from] hylla_config::BoardSearchError),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Tokenizer(#[from] hylla_llm::LlmError),
    #[error("board embedding tokenizer is undeclared")]
    MissingTokenizer,
    #[error("board embeddings are disabled or undeclared")]
    Disabled,
    #[error("board embedding inputs changed before publication")]
    Changed,
    #[error("job declaration does not identify the captured board embedding inputs")]
    UnrelatedDeclaration,
}

impl From<rusqlite::Error> for BoardEmbeddingPublicationError {
    fn from(error: rusqlite::Error) -> Self {
        Self::Connection(error.into())
    }
}

/// Only the settings owner constructs this participant; consumers receive no SQL callback.
#[derive(Clone)]
pub struct BoardEmbeddingSettings {
    pub(crate) connection: hylla_sqlite::Conn,
    pub(crate) policy: Option<hylla_sqlite::LockPolicy>,
}

impl BoardEmbeddingSettings {
    pub fn new(connection: hylla_sqlite::Conn, policy: Option<hylla_sqlite::LockPolicy>) -> Self {
        Self { connection, policy }
    }

    pub async fn capture(&self) -> Result<BoardEmbeddingIdentity, BoardEmbeddingPublicationError> {
        self.connection
            .with_conn(|conn| {
                let tx = rusqlite::Transaction::new_unchecked(
                    conn,
                    rusqlite::TransactionBehavior::Deferred,
                )?;
                let identity = Self::read_identity(&tx)?;
                tx.rollback()?;
                Ok(identity)
            })
            .await
    }

    pub(crate) fn read_identity(
        conn: &rusqlite::Connection,
    ) -> Result<BoardEmbeddingIdentity, BoardEmbeddingPublicationError> {
        let raw: Option<String> = conn
            .query_row(
                "SELECT value FROM settings WHERE key=?",
                [hylla_config::BOARD_SEARCH_KEY],
                |row| row.get(0),
            )
            .optional()?;
        let raw = raw.ok_or(BoardEmbeddingPublicationError::Disabled)?;
        let board: hylla_config::BoardSearchSettings = serde_json::from_str(&raw)?;
        board.validate()?;
        let algo = board
            .embedding_algo()
            .ok_or(BoardEmbeddingPublicationError::Disabled)?;
        let mut statement = conn.prepare("SELECT key,value FROM settings ORDER BY key")?;
        let rows = statement.query_map([], |row| {
            Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        })?;
        let mut declarations = Vec::new();
        for row in rows {
            let (key, value) = row?;
            declarations.push((key, serde_json::from_str::<serde_json::Value>(&value)?));
        }
        let cascade = hylla_config::cascade_over_rows(declarations)?;
        let resolved = hylla_config::resolve_provider_model(&cascade, algo)?;
        let tokenizer = resolved
            .model
            .tokenizer
            .as_ref()
            .ok_or(BoardEmbeddingPublicationError::MissingTokenizer)?;
        hylla_llm::TokenCounter::resolve(&tokenizer.value)?;
        Ok(hylla_config::resolve_board_embedding_identity(
            &cascade, algo,
        )?)
    }
}
