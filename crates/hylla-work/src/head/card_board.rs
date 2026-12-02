//! [`WorkGraph::card_board`]: one card as a board shows it, at the latest write.
//!
//! When the graph holds the board, the card is taken from it, moved forward by
//! what was written since, as every board read moves it. Otherwise the card is
//! read by its id: the card, its thread and what the thread renders, its run
//! when the card is a run's step, its first version, and, when its place is
//! asked, the cards of its column. That read never builds the whole board, so
//! a card opens at the same cost on a board of ten cards and of ten thousand.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures::TryStreamExt;
use hylla_model::{Node, NodeId, Snapshot};
use hylla_settings::SettingsDb;

use super::{BoardOrder, WorkHead};
use crate::settings_request::DecisionsAhead;
use crate::{WorkEdgeKind, WorkError, WorkGraph, WorkNodeKind, WorkNodeVersion, decode};

/// One card and what its board entry is made of, at one write.
#[derive(Clone)]
pub struct CardBoard {
    /// The rows the entry reads: the held board, or the card, its thread and
    /// what that renders, with its run's row when the card is a run's step.
    pub head: WorkHead,
    /// The card's first version, by id: who made it, and when.
    pub created: Arc<BTreeMap<NodeId, WorkNodeVersion>>,
    /// "Your order" of at least the card's own column and the column a
    /// decision ahead sends a card to, with those decisions laid over it;
    /// empty when a card read by its id was asked no place.
    pub order: Arc<BoardOrder>,
    /// The decisions `settings.db` holds whose answers `work.db` does not
    /// hold yet; none when no settings were given.
    pub ahead: DecisionsAhead,
}

/// Whether a read of one card counts its place in its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardPlace {
    /// Counted: a card read by its id then reads every card of its column.
    Counted,
    /// Not counted: the reader shows no place. A card read by its id reads no
    /// other card, and its entry has no position.
    NotShown,
}

/// What an id names at one write, as a read of one card finds it.
pub enum CardBoardRead {
    /// A card, with what its board entry is made of.
    Card(Box<CardBoard>),
    /// A node that is not a card.
    NotACard,
    /// No node: the id was never written, or its node is deleted.
    Missing,
}

impl WorkGraph {
    /// Card `id` at the latest write and what its board entry is made of.
    /// With `settings`, each decision `settings.db` holds is laid over the
    /// order, as every screen shows it. The write it was read at is
    /// [`CardBoard::head`]'s.
    ///
    /// # Errors
    /// A malformed row of the card or its thread, a malformed order row, a
    /// `settings.db` read failure, or storage failure. A failure while the held
    /// board moves forward drops it, as [`board_head`](Self::board_head) does.
    pub async fn card_board(
        &self,
        id: &NodeId,
        settings: Option<&SettingsDb>,
        place: CardPlace,
    ) -> Result<CardBoardRead, WorkError> {
        let Some(board) = self.held_board_now().await? else {
            let at = self.high_water().await?;
            return self.card_by_id(id, at, settings, place).await;
        };
        let mut read = Self::card_on_board(board, id)?;
        if let (CardBoardRead::Card(card), Some(settings)) = (&mut read, settings) {
            card.ahead = DecisionsAhead::read(self, &card.head, settings).await?;
            if !card.ahead.is_empty() {
                card.ahead
                    .reorder(&card.head, Arc::make_mut(&mut card.order))?;
            }
        }
        Ok(read)
    }

    /// The held board at the latest write, when the graph holds one: what a
    /// board read would hand out. `None` when none is held.
    async fn held_board_now(&self) -> Result<Option<super::BoardHead>, WorkError> {
        let mut held = self.board.lock().await;
        if held.is_none() {
            return Ok(None);
        }
        let result = self.board_head_held(&mut held).await;
        if result.is_err() {
            *held = None;
        }
        result.map(Some)
    }

    /// Card `id` as the held `board` shows it.
    fn card_on_board(board: super::BoardHead, id: &NodeId) -> Result<CardBoardRead, WorkError> {
        match board.head.node_ref(id) {
            Ok(node) if node.kind == WorkNodeKind::Card => {}
            Ok(_) => return Ok(CardBoardRead::NotACard),
            Err(WorkError::Storage(hylla_storage::StorageError::NodeNotFound { .. })) => {
                return Ok(CardBoardRead::Missing);
            }
            Err(other) => return Err(other),
        }
        Ok(CardBoardRead::Card(Box::new(CardBoard {
            head: board.head,
            created: board.created,
            order: board.order,
            ahead: DecisionsAhead::default(),
        })))
    }

    /// Card `id` at `at`, read by its id alone, with the decisions
    /// `settings` holds laid over it when given.
    async fn card_by_id(
        &self,
        id: &NodeId,
        at: Snapshot,
        settings: Option<&SettingsDb>,
        place: CardPlace,
    ) -> Result<CardBoardRead, WorkError> {
        let one = std::slice::from_ref(id);
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, one, at)
            .try_collect()
            .await?;
        let Some(row) = rows.first() else {
            return Ok(CardBoardRead::Missing);
        };
        if decode(row)?.kind != WorkNodeKind::Card {
            return Ok(CardBoardRead::NotACard);
        }
        // The earliest version through the pin, as the whole board's first
        // versions name a card's maker.
        let versions: Vec<Node> = self
            .storage
            .node_versions_by_ids_at(&self.scope, one, at)
            .try_collect()
            .await?;
        let mut created = BTreeMap::new();
        if let Some(first) = versions
            .iter()
            .filter(|row| row.core.kind.as_str() == WorkNodeKind::Card.as_str())
            .min_by_key(|row| row.version.snapshot_start)
        {
            let first = WorkNodeVersion {
                node: decode(first)?,
                window: first.version,
            };
            created.insert(id.clone(), first);
        }
        let mut head = self.card_thread_head_at(id, at).await?;
        self.hold_step_run(&mut head, id, at).await?;
        let ahead = match settings {
            Some(settings) => DecisionsAhead::read(self, &head, settings).await?,
            None => DecisionsAhead::default(),
        };
        let order = match place {
            CardPlace::Counted => {
                let facts = self.card_facts_of_at(one, at).await?;
                self.board_places_around_at(&facts, &ahead, at).await?.0
            }
            CardPlace::NotShown => BoardOrder::default(),
        };
        Ok(CardBoardRead::Card(Box::new(CardBoard {
            head,
            created: Arc::new(created),
            order: Arc::new(order),
            ahead,
        })))
    }

    /// Adds to `head` the row of the run card `id` is a step of, when it is
    /// one and that run has a row at `at`: a thread read follows no
    /// `step_of` edge, and a run's card is shown with its run.
    async fn hold_step_run(
        &self,
        head: &mut WorkHead,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<(), WorkError> {
        let run = head.from.get(id).and_then(|edges| {
            edges
                .iter()
                .find(|edge| edge.relation_kind.as_deref() == Some(WorkEdgeKind::StepOf.as_str()))
                .map(|edge| edge.to.clone())
        });
        let Some(run) = run.filter(|run| !head.rows.contains_key(run)) else {
            return Ok(());
        };
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, std::slice::from_ref(&run), at)
            .try_collect()
            .await?;
        if let Some(row) = rows.into_iter().next() {
            Arc::make_mut(&mut head.decoded)
                .insert(run.clone(), Arc::new(std::sync::OnceLock::new()));
            Arc::make_mut(&mut head.rows).insert(run, Arc::new(row));
        }
        Ok(())
    }
}
