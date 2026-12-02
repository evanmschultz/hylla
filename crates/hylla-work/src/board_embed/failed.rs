//! The failed list and its retry, for an orchestrator.
//!
//! A piece the worker failed `max_tries` times is not found by meaning.
//! This lists such pieces with the class of their last failure, and puts
//! them back to waiting, so the worker's publish embeds them; nothing here
//! writes a vector.
//!
//! A failed piece is listed, counted or put back only when its card is one
//! the caller may read, by the rule the worker's last read uses
//! ([`CardRule`]): a card whose stored or decided column is private or
//! undeclared is left out, and so is a card whose rule cannot be read, and
//! an entry whose card is not found. This core alone decides what a caller
//! sees. The reason shown is the class text the worker stored, never the
//! piece's text.

use std::collections::HashMap;

use hylla_model::{NodeId, Snapshot};
use hylla_settings::SettingsDb;
use hylla_storage::StorageError;
use hylla_storage_sqlite::{BoardEmbedFailed, SqliteError, SqliteStorage};
use serde::Serialize;

use super::pieces::CardRule;
use crate::{WorkError, WorkGraph, WorkNodeKind};

/// The list's length when the caller names none.
pub const FAILED_LIST_DEFAULT: usize = 50;
/// The most one list returns.
pub const FAILED_LIST_MOST: usize = 200;

/// Failed rows read from the file at once while the list is filtered.
const READ_PAGE: u32 = 200;
/// Rows put back in one transaction.
const RETRY_CHUNK: usize = 500;

/// What a failed piece is on its card's thread.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FailedPieceKind {
    /// The card's own title and text.
    Card,
    Comment,
    /// A question, an answer or an outcome.
    Entry,
}

/// One failed piece the caller may read.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FailedPiece {
    /// The node whose text failed.
    pub node: NodeId,
    pub kind: FailedPieceKind,
    /// The card the piece is, or hangs on.
    pub card_key: String,
    /// The class of the last failure, as the worker stored it.
    pub reason: Option<String>,
    pub tries: u32,
    /// When it was marked failed, in milliseconds on the worker's clock.
    pub failed_at_ms: i64,
}

/// The failed pieces the caller may read, oldest failure first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct FailedPage {
    pub pieces: Vec<FailedPiece>,
}

fn storage(error: SqliteError) -> WorkError {
    WorkError::Storage(StorageError::from(error))
}

/// The cards already decided in one call: their key, or `None` when the
/// caller may not read them.
type Seen = HashMap<NodeId, Option<String>>;

struct Lister<'a> {
    graph: &'a WorkGraph,
    file: &'a SqliteStorage,
    rule: CardRule<'a>,
    /// Only pieces of this card, when set.
    card: Option<&'a NodeId>,
    seen: Seen,
}

/// Whether the rule's answer lets the caller read a card. A rule that cannot
/// be read hides the card as a private one is hidden: an error would tell
/// the caller that the card exists.
fn may_read(holds: Result<Option<String>, WorkError>) -> bool {
    matches!(holds, Ok(None))
}

impl Lister<'_> {
    /// The card `row` is, or hangs on, when the caller may read it and it
    /// is the card asked for. The card asked for is checked before the card
    /// is read.
    async fn visible(
        &mut self,
        row: &BoardEmbedFailed,
    ) -> Result<Option<(FailedPieceKind, String)>, WorkError> {
        let kind = match WorkNodeKind::of_id(&row.node_id) {
            Some(WorkNodeKind::Card) => FailedPieceKind::Card,
            Some(WorkNodeKind::Comment) => FailedPieceKind::Comment,
            _ => FailedPieceKind::Entry,
        };
        let card = match kind {
            FailedPieceKind::Card => Some(row.node_id.clone()),
            _ => self.graph.entry_card(&row.node_id).await?,
        };
        let Some(card) = card else {
            return Ok(None);
        };
        if self.card.is_some_and(|wanted| *wanted != card) {
            return Ok(None);
        }
        if let Some(seen) = self.seen.get(&card) {
            return Ok(seen.clone().map(|key| (kind, key)));
        }
        let node = match self.graph.node(&card).await {
            Ok(node) => Some(node),
            Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => None,
            Err(error) => return Err(error),
        };
        let readable = match node {
            Some(node) => may_read(self.rule.card_holds(&node).await),
            None => false,
        };
        let key = if readable {
            Some(self.graph.key_of(&card).await?)
        } else {
            None
        };
        self.seen.insert(card, key.clone());
        Ok(key.map(|key| (kind, key)))
    }

    /// Up to `limit` failed pieces the caller may read, oldest first, each
    /// with the version that failed.
    async fn list(&mut self, limit: usize) -> Result<Vec<(Snapshot, FailedPiece)>, WorkError> {
        let scope = self.graph.scope.clone();
        let mut pieces = Vec::new();
        let mut after: Option<BoardEmbedFailed> = None;
        loop {
            let page = self
                .file
                .board_embed_failed_page(&scope, after.as_ref(), READ_PAGE)
                .await
                .map_err(storage)?;
            for row in &page {
                if let Some((kind, card_key)) = self.visible(row).await? {
                    let piece = FailedPiece {
                        node: row.node_id.clone(),
                        kind,
                        card_key,
                        reason: row.last_error.clone(),
                        tries: row.tries,
                        failed_at_ms: row.failed_at_ms,
                    };
                    pieces.push((row.snapshot_start, piece));
                    if pieces.len() == limit {
                        return Ok(pieces);
                    }
                }
            }
            if page.len() < READ_PAGE as usize {
                return Ok(pieces);
            }
            after = page.last().cloned();
        }
    }
}

fn lister<'a>(
    graph: &'a WorkGraph,
    settings: &'a SettingsDb,
    columns: &'a crate::BoardColumns,
    card: Option<&'a NodeId>,
) -> Result<Lister<'a>, WorkError> {
    let file = graph.file.as_deref().ok_or(WorkError::VectorsNeedAFile)?;
    Ok(Lister {
        graph,
        file,
        rule: CardRule {
            graph,
            settings,
            columns,
        },
        card,
        seen: Seen::new(),
    })
}

async fn columns(settings: &SettingsDb) -> Result<crate::BoardColumns, WorkError> {
    crate::board_columns(settings)
        .await
        .map_err(|e| WorkError::SettingsRead(Box::new(e)))
}

/// The failed pieces the caller may read, oldest failure first: all of
/// them, or those of `card` alone. `limit` defaults to
/// [`FAILED_LIST_DEFAULT`] and is held to 1 through [`FAILED_LIST_MOST`].
/// A card the caller may not read, that is not found, or whose rule cannot
/// be read lists nothing.
///
/// # Errors
/// [`WorkError::VectorsNeedAFile`] for a graph built over storage alone;
/// [`WorkError::SettingsRead`] when the columns cannot be read; storage
/// failure.
pub async fn board_embed_failed(
    graph: &WorkGraph,
    settings: &SettingsDb,
    card: Option<&NodeId>,
    limit: Option<usize>,
) -> Result<FailedPage, WorkError> {
    let limit = limit
        .unwrap_or(FAILED_LIST_DEFAULT)
        .clamp(1, FAILED_LIST_MOST);
    let columns = columns(settings).await?;
    let mut lister = lister(graph, settings, &columns, card)?;
    let pieces = lister.list(limit).await?;
    Ok(FailedPage {
        pieces: pieces.into_iter().map(|(_, piece)| piece).collect(),
    })
}

/// Puts back to waiting, with no tries, the failed pieces the caller may
/// read: all of them, or those of `card` alone, as
/// [`board_embed_failed`] would list them with no limit. The worker then
/// embeds them. Returns how many were put back; a piece no longer failed
/// when its turn comes is left as it is and not counted.
///
/// # Errors
/// As [`board_embed_failed`].
pub async fn board_embed_retry(
    graph: &WorkGraph,
    settings: &SettingsDb,
    card: Option<&NodeId>,
) -> Result<u64, WorkError> {
    let columns = columns(settings).await?;
    let mut lister = lister(graph, settings, &columns, card)?;
    let keys: Vec<(NodeId, Snapshot)> = lister
        .list(usize::MAX)
        .await?
        .into_iter()
        .map(|(version, piece)| (piece.node, version))
        .collect();
    let mut put_back = 0;
    for chunk in keys.chunks(RETRY_CHUNK) {
        put_back += lister
            .file
            .board_embed_retry_failed_keys(&graph.scope, chunk)
            .await
            .map_err(storage)?;
    }
    Ok(put_back)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_rule_that_cannot_be_read_hides_the_card() {
        assert!(may_read(Ok(None)), "control: a public card is read");
        assert!(!may_read(Ok(Some("private column".to_owned()))));
        assert!(!may_read(Err(WorkError::VectorsNeedAFile)));
    }
}
