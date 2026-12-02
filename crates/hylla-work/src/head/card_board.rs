//! [`WorkGraph::card_board`]: one card as a board shows it, at the latest write.
//!
//! When the graph holds the board, the card is taken from it, moved forward by
//! what was written since, as every board read moves it. Otherwise the card is
//! read by its id: the card, its thread and what the thread renders, its run
//! when the card is a run's step, its first version, and, when its place is
//! asked, the cards of its column. That read never builds the whole board: it
//! does not grow with the cards of other columns. It grows with the card's own
//! column, one small order row per card there, and with each pending decision,
//! which adds its card's row. The column a decision sends its card to is read
//! only when the decision moves this card there: no other card's decision can
//! change this card's place.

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
    /// "Your order" with the decisions ahead laid over it, holding at least the
    /// column the card shows in; empty when a card read by its id was asked no
    /// place.
    pub order: Arc<BoardOrder>,
    /// The decisions `settings.db` holds whose answers `work.db` does not
    /// hold yet; none when no settings were given.
    pub ahead: DecisionsAhead,
}

/// Whether a read of one card counts its place in its column.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CardPlace {
    /// Counted: a card read by its id then reads the order row of every card
    /// of its column, and of the column a pending decision on it moves it to.
    Counted,
    /// Not counted: the reader shows no place. A card read by its id reads no
    /// other card, and its entry has no position. A card taken from a held
    /// board keeps the position the board already holds: it costs no read.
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
                self.card_place_at(&facts, &ahead, at).await?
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

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{ArtifactRef, NodeId, Scope};

    use super::{CardBoardRead, CardPlace};
    use crate::{
        Author, DeclaredColumns, NewCard, NewWorkNode, WorkEdgeKind, WorkGraph, WorkNode,
        WorkNodeKind,
    };

    async fn graph(storage: &Arc<hylla_storage_sqlite::SqliteStorage>) -> WorkGraph {
        let storage: Arc<dyn hylla_storage::Storage> = storage.clone();
        WorkGraph::from_storage(storage).await.expect("schema")
    }

    fn author() -> Author {
        Author::new("orchestrator").expect("author")
    }

    fn columns() -> DeclaredColumns {
        DeclaredColumns::new(["todo", "done"]).expect("columns")
    }

    async fn card(work: &WorkGraph, key: &str, column: &str) -> WorkNode {
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author: author(),
                title: format!("Card {key}"),
                column: column.to_owned(),
                body: "What it is about.".to_owned(),
                to: Vec::new(),
            },
            &columns(),
        )
        .await
        .expect("card")
    }

    async fn made(
        work: &WorkGraph,
        kind: WorkNodeKind,
        key: &str,
        body: &str,
        edges: &[(WorkEdgeKind, NodeId)],
    ) -> WorkNode {
        work.create(
            NewWorkNode {
                kind,
                key: key.to_owned(),
                author: author(),
                body: body.to_owned(),
                to: Vec::new(),
            },
            edges,
        )
        .await
        .expect("node")
    }

    /// What a read of one id found, in a form a case can name.
    #[derive(Debug, PartialEq, Eq)]
    enum Found {
        Card,
        NotACard,
        Missing,
    }

    fn found(read: &CardBoardRead) -> Found {
        match read {
            CardBoardRead::Card(_) => Found::Card,
            CardBoardRead::NotACard => Found::NotACard,
            CardBoardRead::Missing => Found::Missing,
        }
    }

    /// A board of one store: a free card with a comment, a card beside it, an
    /// archived card, a run with a step card, and a card another scope's
    /// graph wrote into the same store.
    struct Seeded {
        store: Arc<hylla_storage_sqlite::SqliteStorage>,
        free: NodeId,
        beside: NodeId,
        comment: NodeId,
        archived: NodeId,
        run: NodeId,
        step: NodeId,
        elsewhere: NodeId,
    }

    async fn seeded() -> Seeded {
        let store = Arc::new(
            hylla_storage_sqlite::SqliteStorage::open_in_memory()
                .await
                .expect("open work.db"),
        );
        let work = graph(&store).await;
        let beside = card(&work, "beside", "todo").await.id;
        let free = card(&work, "free", "todo").await.id;
        let comment = made(
            &work,
            WorkNodeKind::Comment,
            "on-free",
            "A comment.",
            &[(WorkEdgeKind::On, free.clone())],
        )
        .await
        .id;
        let archived = card(&work, "archived", "todo").await;
        work.archive_card(&archived, author())
            .await
            .expect("archive");
        let run = made(&work, WorkNodeKind::Run, "run%2F0", "wf-unit", &[])
            .await
            .id;
        let step = made(
            &work,
            WorkNodeKind::Card,
            "run%2F0:step%3A0",
            "todo",
            &[(WorkEdgeKind::StepOf, run.clone())],
        )
        .await
        .id;
        let mut other = graph(&store).await;
        other.artifact = ArtifactRef::new("hylla.work.other", "main").expect("artifact");
        other.scope = Scope::Artifact(other.artifact.clone());
        let elsewhere = card(&other, "elsewhere", "todo").await.id;
        Seeded {
            store,
            free,
            beside,
            comment,
            archived: archived.id,
            run,
            step,
            elsewhere,
        }
    }

    /// What each id names, the same whether the graph holds the board or
    /// reads the card by its id: a card, a node that is not one, or nothing.
    /// A card another scope wrote is nothing to this graph.
    #[tokio::test]
    async fn each_id_reads_as_what_it_names_with_and_without_a_held_board() {
        let s = seeded().await;
        let never = graph(&s.store)
            .await
            .id_for(WorkNodeKind::Card, "never-made")
            .expect("id");
        let cases = [
            ("a free card", s.free.clone(), Found::Card),
            ("an archived card", s.archived.clone(), Found::Card),
            ("a run's step card", s.step.clone(), Found::Card),
            ("an id never written", never, Found::Missing),
            ("a comment", s.comment.clone(), Found::NotACard),
            ("a run", s.run.clone(), Found::NotACard),
            (
                "a card in another scope",
                s.elsewhere.clone(),
                Found::Missing,
            ),
        ];
        for held in [false, true] {
            for (name, id, expected) in &cases {
                let work = graph(&s.store).await;
                if held {
                    work.board_head().await.expect("board");
                }
                let read = work
                    .card_board(id, None, CardPlace::Counted)
                    .await
                    .expect("read");
                assert_eq!(found(&read), *expected, "{name}, board held: {held}");
            }
        }
    }

    /// A free card read by its id holds its thread, its first version and its
    /// place among its column's cards; asked no place, it reads no column.
    #[tokio::test]
    async fn a_free_card_read_by_id_holds_its_thread_maker_and_place() {
        let s = seeded().await;
        let work = graph(&s.store).await;
        let CardBoardRead::Card(read) = work
            .card_board(&s.free, None, CardPlace::Counted)
            .await
            .expect("read")
        else {
            panic!("a card");
        };
        assert!(read.head.rows.contains_key(&s.comment), "its thread");
        assert_eq!(
            read.created
                .get(&s.free)
                .map(|first| first.node.author.as_str()),
            Some("orchestrator"),
            "its maker"
        );
        let free = read.order.position("todo", &s.free);
        let beside = read.order.position("todo", &s.beside);
        assert!(free.is_some() && beside.is_some(), "its column is placed");
        assert_ne!(free, beside);
        let CardBoardRead::Card(read) = work
            .card_board(&s.free, None, CardPlace::NotShown)
            .await
            .expect("read")
        else {
            panic!("a card");
        };
        assert!(
            read.order.columns.is_empty(),
            "no place asked, no column read"
        );
    }

    /// With a held board the place costs no read, so a card is placed even
    /// when no place was asked.
    #[tokio::test]
    async fn a_held_board_places_the_card_even_when_no_place_is_asked() {
        let s = seeded().await;
        let work = graph(&s.store).await;
        work.board_head().await.expect("board");
        let CardBoardRead::Card(read) = work
            .card_board(&s.free, None, CardPlace::NotShown)
            .await
            .expect("read")
        else {
            panic!("a card");
        };
        assert!(read.order.position("todo", &s.free).is_some());
    }

    /// An archived card takes no place in a column, so its read places no
    /// column and gives it no position.
    #[tokio::test]
    async fn an_archived_card_read_by_id_reads_no_column() {
        let s = seeded().await;
        let work = graph(&s.store).await;
        let CardBoardRead::Card(read) = work
            .card_board(&s.archived, None, CardPlace::Counted)
            .await
            .expect("read")
        else {
            panic!("a card");
        };
        assert!(read.order.columns.is_empty(), "no column is read");
        assert_eq!(read.order.position("todo", &s.archived), None);
    }

    /// A run's step card is shown with its run, so its read holds the run's
    /// row though its thread names no run; a free card's holds none.
    #[tokio::test]
    async fn a_step_card_read_by_id_holds_its_runs_row() {
        let s = seeded().await;
        let work = graph(&s.store).await;
        for (name, id, holds_run) in [
            ("a run's step card", &s.step, true),
            ("a free card", &s.free, false),
        ] {
            let CardBoardRead::Card(read) = work
                .card_board(id, None, CardPlace::Counted)
                .await
                .expect("read")
            else {
                panic!("{name}: a card");
            };
            assert_eq!(read.head.rows.contains_key(&s.run), holds_run, "{name}");
        }
    }
}
