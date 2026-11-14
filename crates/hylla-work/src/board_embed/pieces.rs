//! The pieces port: what the board declares, and what each queued piece may
//! send, decided exactly as board search decides what it embeds.

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use hylla_board_embed::{Declared, PieceNow, Pieces, PortError};
use hylla_model::{NodeId, Snapshot};
use hylla_settings::{SettingsChangeToken, SettingsDb};
use hylla_storage::StorageError;

use super::declaration::Declaration;
use crate::search::{MatchField, joined, text_piece};
use crate::{WorkError, WorkGraph, WorkNode, WorkNodeKind};

fn work(error: WorkError) -> PortError {
    PortError::new(format!("the board: {error}"))
}

/// The marks the revision was last read at.
#[derive(Default)]
struct Seen {
    marks: Option<(SettingsChangeToken, Snapshot)>,
    revision: u64,
}

/// What the worker reads before it sends anything.
pub struct BoardPieces {
    graph: Arc<WorkGraph>,
    settings: SettingsDb,
    declaration: Declaration,
    seen: Mutex<Seen>,
}

impl BoardPieces {
    pub(crate) fn new(graph: Arc<WorkGraph>, declaration: Declaration) -> Self {
        Self {
            graph,
            settings: declaration.settings.clone(),
            declaration,
            seen: Mutex::new(Seen::default()),
        }
    }

    /// The card a thread entry hangs on, read whole. `None` when the entry
    /// hangs on no card, or that card is gone.
    async fn card_of(&self, entry: &NodeId) -> Result<Option<WorkNode>, PortError> {
        let Some(card) = self.graph.entry_card(entry).await.map_err(work)? else {
            return Ok(None);
        };
        match self.graph.node(&card).await {
            Ok(node) => Ok(Some(node)),
            Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => Ok(None),
            Err(error) => Err(work(error)),
        }
    }

    /// Whether the card's stored column keeps its text from the model. A
    /// private column is never sent. A column the board no longer declares
    /// is held too: its privacy cannot be known.
    async fn column_holds(&self, column: Option<&str>) -> Result<Option<String>, PortError> {
        let Some(column) = column else {
            return Ok(None);
        };
        let columns = crate::board_columns(&self.settings)
            .await
            .map_err(|e| PortError::new(format!("the board columns: {e}")))?;
        if columns.is_private(column) {
            return Ok(Some("private column".to_owned()));
        }
        if !columns.list().iter().any(|c| c.name == column) {
            return Ok(Some("column not declared".to_owned()));
        }
        Ok(None)
    }

    /// A thread entry's text, ruled by the column of the card it hangs on.
    async fn entry(&self, node: &WorkNode, field: MatchField) -> Result<Text, PortError> {
        if node.is_board_change() {
            return Ok(Text::Gone);
        }
        let Some(card) = self.card_of(&node.id).await? else {
            return Ok(Text::Gone);
        };
        if let Some(reason) = self.column_holds(card.column.as_deref()).await? {
            return Ok(Text::Held(reason));
        }
        let comments = self.declaration.embed_comments().await?;
        Ok(match text_piece(0, field, node).embedded(comments) {
            Some(text) => Text::Send(text.to_owned()),
            None => Text::Held("comments are not embedded".to_owned()),
        })
    }

    async fn text(&self, node: &WorkNode) -> Result<Text, PortError> {
        Ok(match node.kind {
            // A card with no column is a run's step: search embeds none.
            WorkNodeKind::Card => match node.column.as_deref() {
                None => Text::Gone,
                Some(column) => match self.column_holds(Some(column)).await? {
                    Some(reason) => Text::Held(reason),
                    None => Text::Send(joined(node.title.as_deref(), &node.body)),
                },
            },
            WorkNodeKind::Comment => self.entry(node, MatchField::Comment).await?,
            WorkNodeKind::Question => self.entry(node, MatchField::Question).await?,
            WorkNodeKind::Answer => self.entry(node, MatchField::Answer).await?,
            WorkNodeKind::Outcome => self.entry(node, MatchField::Outcome).await?,
            // Files, drafts and every other kind carry no text search embeds.
            _ => Text::Gone,
        })
    }
}

/// What one piece may send.
enum Text {
    Gone,
    Held(String),
    Send(String),
}

#[async_trait]
impl Pieces for BoardPieces {
    async fn declared(&self) -> Result<Declared, PortError> {
        let Some(current) = self.declaration.current().await? else {
            return Ok(Declared::Off);
        };
        let stored = self.graph.vector_index_width().await.map_err(work)?;
        Ok(match stored {
            // The host that applies the setting makes the index; this piece
            // never makes it, so nothing can be published yet.
            None => Declared::WidthDiffers {
                reason: format!(
                    "the board's vector index is not made yet; `models.{}` is {} wide",
                    current.algo, current.width
                ),
            },
            Some(stored) if stored != current.width => Declared::WidthDiffers {
                reason: format!(
                    "`models.{}` is {} wide, the board's vector index is {stored} wide",
                    current.algo, current.width
                ),
            },
            Some(_) => Declared::Usable {
                generation: current.generation,
            },
        })
    }

    /// Moves when settings change (a column turned private, a switch turned
    /// off) or when the board is written (a card moved into a private
    /// column). It may move when nothing relevant changed; it never stays
    /// still when something did.
    async fn revision(&self) -> Result<u64, PortError> {
        let token = self
            .settings
            .change_token()
            .await
            .map_err(|e| PortError::new(format!("the settings change token: {e}")))?;
        let mark = self.graph.high_water().await.map_err(work)?;
        let mut seen = self
            .seen
            .lock()
            .map_err(|_| PortError::new("the revision lock was poisoned"))?;
        if seen.marks != Some((token, mark)) {
            seen.marks = Some((token, mark));
            seen.revision += 1;
        }
        Ok(seen.revision)
    }

    /// The card's stored column decides, not a pending settings decision
    /// laid over it: the text goes out only when the column it sits in now
    /// allows it.
    async fn read(&self, node_id: &NodeId, version_start: Snapshot) -> Result<PieceNow, PortError> {
        let row = match self
            .graph
            .storage
            .get_node(&self.graph.scope, node_id)
            .await
        {
            Ok(row) => row,
            Err(StorageError::NodeNotFound { .. }) => return Ok(PieceNow::Gone),
            Err(error) => return Err(work(WorkError::Storage(error))),
        };
        if row.version.version_start != version_start {
            return Ok(PieceNow::Gone);
        }
        let node = crate::decode(&row).map_err(work)?;
        Ok(match self.text(&node).await? {
            Text::Gone => PieceNow::Gone,
            Text::Held(reason) => PieceNow::Held { reason },
            Text::Send(text) => PieceNow::Allowed {
                text,
                fingerprint: row.core.content_fingerprint(),
            },
        })
    }
}
