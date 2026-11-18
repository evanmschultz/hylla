//! The pieces port: what the board declares, and what each queued piece may
//! send, decided exactly as board search decides what it embeds.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::TryStreamExt;
use hylla_board_embed::{Declared, PieceNow, Pieces, PortError};
use hylla_model::{NodeId, Snapshot};
use hylla_settings::{SettingsChangeToken, SettingsDb};
use hylla_storage::StorageError;

use super::declaration::Declaration;
use crate::search::{MatchField, joined, text_piece};
use crate::settings_request::DecisionsAhead;
use crate::{BoardColumns, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};

fn work(error: WorkError) -> PortError {
    PortError::new(format!("the board: {error}"))
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, PortError> {
    mutex
        .lock()
        .map_err(|_| PortError::new("the pieces lock was poisoned"))
}

/// Why `column` keeps a card's text from the model, if it does. A column
/// the board no longer declares is held: its privacy cannot be known.
fn holds(columns: &BoardColumns, column: &str) -> Option<&'static str> {
    if columns.is_private(column) {
        Some("private column")
    } else if columns.list().iter().any(|c| c.name == column) {
        None
    } else {
        Some("column not declared")
    }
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
    /// The generation [`Pieces::declared`] last called usable: the one the
    /// worker bound the model to for this turn. `None` when it said off or
    /// too wide, or before it was asked.
    turn: Mutex<Option<String>>,
}

impl BoardPieces {
    pub(crate) fn new(graph: Arc<WorkGraph>, declaration: Declaration) -> Self {
        Self {
            graph,
            settings: declaration.settings.clone(),
            declaration,
            seen: Mutex::new(Seen::default()),
            turn: Mutex::new(None),
        }
    }

    async fn declared_now(&self) -> Result<Declared, PortError> {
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

    /// Why the declaration now keeps text from the model, read fresh: board
    /// embedding is off, or the declared model is not the one this turn's
    /// model was bound to, so a send would go to a model no one declares.
    async fn declaration_holds(&self) -> Result<Option<String>, PortError> {
        let Some(current) = self.declaration.current().await? else {
            return Ok(Some("board embedding is off".to_owned()));
        };
        let turn = lock(&self.turn)?;
        Ok((turn.as_deref() != Some(current.generation.as_str()))
            .then(|| "the declared model changed".to_owned()))
    }

    /// The column a decision `settings.db` holds and the board does not yet
    /// will move `card` to, read as search reads it. `None` when no such
    /// decision is on `card`. With no open settings request on the board
    /// this is two indexed reads; otherwise the requests' rows, and the
    /// decision rows of those on `card`.
    async fn decided_column(
        &self,
        card: &NodeId,
        stored: &str,
    ) -> Result<Option<String>, PortError> {
        let at = self.graph.high_water().await.map_err(work)?;
        let pending: Vec<NodeId> = self
            .graph
            .storage
            .work_pending_request_ids(self.graph.scope.clone(), at)
            .try_collect()
            .await
            .map_err(|e| work(e.into()))?;
        if pending.is_empty() {
            return Ok(None);
        }
        let head = self
            .graph
            .narrow_head(Vec::new(), pending, at)
            .await
            .map_err(work)?;
        let cards = BTreeSet::from([card.clone()]);
        let ahead = DecisionsAhead::read_on_cards(&self.graph, &head, &self.settings, &cards)
            .await
            .map_err(work)?;
        Ok(ahead
            .column_of(card, Some(stored))
            .filter(|decided| *decided != stored)
            .map(str::to_owned))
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

    /// Whether `card`'s column keeps its text from the model: the column it
    /// is stored in, or the one a decision not yet written moves it to, as
    /// search shows it. Either one private or undeclared holds it. A
    /// decision that cannot be read is an error, so nothing is sent.
    async fn column_holds(&self, card: &NodeId, stored: &str) -> Result<Option<String>, PortError> {
        let columns = crate::board_columns(&self.settings)
            .await
            .map_err(|e| PortError::new(format!("the board columns: {e}")))?;
        if let Some(reason) = holds(&columns, stored) {
            return Ok(Some(reason.to_owned()));
        }
        let Some(decided) = self.decided_column(card, stored).await? else {
            return Ok(None);
        };
        Ok(holds(&columns, &decided).map(|reason| format!("decided into a {reason}")))
    }

    /// Whether a card with no column of its own is a run's step, by its
    /// outgoing `StepOf` edge: one edge read of that card's outgoing edges.
    async fn is_step(&self, card: &NodeId) -> Result<bool, PortError> {
        Ok(self
            .graph
            .edges_from(card)
            .await
            .map_err(work)?
            .iter()
            .any(|e| e.kind == WorkEdgeKind::StepOf))
    }

    /// Why the column of `card` keeps the text of an entry on it from the
    /// model, as search reads that column. A step's body is its column, and
    /// no settings decision moves a step. A card with no column that is no
    /// step has no column to call public, so its entries are held.
    async fn card_holds(&self, card: &WorkNode) -> Result<Option<String>, PortError> {
        if let Some(column) = card.column.as_deref() {
            return self.column_holds(&card.id, column).await;
        }
        if !self.is_step(&card.id).await? {
            return Ok(Some("its card has no column".to_owned()));
        }
        let columns = crate::board_columns(&self.settings)
            .await
            .map_err(|e| PortError::new(format!("the board columns: {e}")))?;
        Ok(holds(&columns, &card.body).map(str::to_owned))
    }

    /// A thread entry's text, ruled by the column of the card it hangs on.
    /// An entry whose card is not found is held, not gone: no queue trigger
    /// watches the edge to its card, so a row dropped now never comes back.
    /// A comment while the switch for comments is off is parked, checked
    /// before the card's reads: only that setting releases it.
    async fn entry(&self, node: &WorkNode, field: MatchField) -> Result<Text, PortError> {
        if node.is_board_change() {
            return Ok(Text::Gone);
        }
        if field == MatchField::Comment && !self.declaration.embed_comments().await? {
            return Ok(Text::Parked("comments are not embedded".to_owned()));
        }
        let Some(card) = self.card_of(&node.id).await? else {
            return Ok(Text::Held("its card is not found".to_owned()));
        };
        if let Some(reason) = self.card_holds(&card).await? {
            return Ok(Text::Held(reason));
        }
        Ok(match text_piece(0, field, node).embedded(true) {
            Some(text) => Text::Send(text.to_owned()),
            None => Text::Held("it has no text to embed".to_owned()),
        })
    }

    async fn text(&self, node: &WorkNode) -> Result<Text, PortError> {
        Ok(match node.kind {
            // A card with no column is a run's step: search embeds none.
            WorkNodeKind::Card => match node.column.as_deref() {
                None => Text::Gone,
                Some(column) => match self.column_holds(&node.id, column).await? {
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
    /// Its queue row goes: what the queue's triggers own, a non-text kind
    /// or a card search embeds none of.
    Gone,
    Held(String),
    Parked(String),
    Send(String),
}

#[async_trait]
impl Pieces for BoardPieces {
    /// Keeps the generation it calls usable, which the worker binds the
    /// model to, so [`Pieces::read`] can hold text a later declaration would
    /// send elsewhere. A failed read keeps none.
    async fn declared(&self) -> Result<Declared, PortError> {
        *lock(&self.turn)? = None;
        let declared = self.declared_now().await?;
        if let Declared::Usable { generation } = &declared {
            *lock(&self.turn)? = Some(generation.clone());
        }
        Ok(declared)
    }

    /// Moves when settings change (a column turned private, a switch turned
    /// off, another model declared, a settings decision recorded) or when
    /// the board is written (a card moved into a private column). It may
    /// move when nothing relevant changed; it never stays still when
    /// something did.
    async fn revision(&self) -> Result<u64, PortError> {
        let token = self
            .settings
            .change_token()
            .await
            .map_err(|e| PortError::new(format!("the settings change token: {e}")))?;
        let mark = self.graph.high_water().await.map_err(work)?;
        let mut seen = lock(&self.seen)?;
        if seen.marks != Some((token, mark)) {
            seen.marks = Some((token, mark));
            seen.revision += 1;
        }
        Ok(seen.revision)
    }

    /// The last read before text leaves the machine, so it fails closed.
    /// A gone piece is gone first, never held; a run's step card is gone, as
    /// search embeds none. Then text is held when its card's stored column,
    /// or the column a decision not yet written moves that card to, is
    /// private or undeclared. An entry on a run's step is held when the
    /// step's body, its column, is private or undeclared; an entry on a
    /// card with no column that is no step is held, and so is an entry
    /// whose card is not found. A comment is parked while the switch for
    /// comments is off. Text is also held when board embedding is off, or
    /// when the declared model is not the one this turn bound. A decision
    /// that cannot be read is an error, and the worker then sends nothing.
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
            Text::Parked(reason) => PieceNow::Parked { reason },
            Text::Send(text) => match self.declaration_holds().await? {
                Some(reason) => PieceNow::Held { reason },
                None => PieceNow::Allowed {
                    text,
                    fingerprint: row.core.content_fingerprint(),
                },
            },
        })
    }

    /// Comments are the only parked pieces; the switch that parks them is
    /// read fresh.
    async fn parked_lifted(&self) -> Result<bool, PortError> {
        self.declaration.embed_comments().await
    }
}
