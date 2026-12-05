//! [`WorkGraph::card_board`]: one card as a board shows it, at the latest write.
//!
//! When the graph holds the board, the card is taken from it, moved forward by
//! what was written since, as every board read moves it. Otherwise the card is
//! read by its id: the card, its thread and what the thread renders, its run
//! when the card is a run's step, its first version, and, when its place is
//! asked, the cards of the columns it shows in. That read never builds the
//! whole board: it does not grow with the cards of other columns. It grows with
//! the columns it shows in, one small order row per card there. The settings
//! requests open on the board cost two reads however many there are: their
//! ids, and the edges that name their cards, with no body. A pending decision
//! is read in full only when it can change what this card shows: one on this
//! card or on a card of a column it shows in adds its request's reads. When
//! this card shows in the column decisions send cards to, every pending
//! decision can, so each adds its request's reads, and a decided card of
//! another column adds its own row. That column is read only when this card
//! shows there: when it sits there, or a decision on it sends it there.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use futures::TryStreamExt;
use hylla_model::{Node, NodeId, Snapshot};
use hylla_settings::SettingsDb;

use super::{BoardOrder, WorkHead};
use crate::settings_request::{DecisionsAhead, OpenRequests, decided_column};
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
    /// hold yet; none when the place was asked with no settings, or not asked.
    pub ahead: DecisionsAhead,
}

/// Whether a read of one card counts its place in its column, and with which
/// settings. Only a counted place lays decisions over the card, so a place
/// not shown carries no settings.
#[derive(Clone, Copy)]
pub enum CardPlace<'a> {
    /// Counted: a card read by its id then reads the order row of every card
    /// of its column, and of the column a pending decision on it moves it to.
    /// With settings, each decision `settings.db` holds is laid over the
    /// order, as every screen shows it.
    Counted(Option<&'a SettingsDb>),
    /// Not counted: the reader shows no place. A card read by its id reads no
    /// other card and no decision, and its entry has no position. A card taken
    /// from a held board keeps the position the board already holds: it costs
    /// no read, and no decision is laid over it.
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
    /// A place counted with settings has each decision `settings.db` holds
    /// laid over the order, as every screen shows it ([`CardPlace`]). The
    /// write it was read at is [`CardBoard::head`]'s.
    ///
    /// # Errors
    /// A malformed row of the card or its thread, a malformed order row, a
    /// `settings.db` read failure, or storage failure. A card taken from the
    /// held board reads every pending decision, so it fails on any as the whole
    /// board's read does; a card read by its id reads only the decisions that
    /// can change what it shows, and fails on no other. A failure while the
    /// held board moves forward drops it, as [`board_head`](Self::board_head)
    /// does.
    pub async fn card_board(
        &self,
        id: &NodeId,
        place: CardPlace<'_>,
    ) -> Result<CardBoardRead, WorkError> {
        let Some(board) = self.held_board_now().await? else {
            let at = self.high_water().await?;
            return self.card_by_id(id, at, place).await;
        };
        let mut read = Self::card_on_board(board, id)?;
        if let (CardBoardRead::Card(card), CardPlace::Counted(Some(settings))) = (&mut read, place)
        {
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

    /// Card `id` at `at`, read by its id alone, with the decisions the
    /// settings of a counted `place` hold laid over it.
    async fn card_by_id(
        &self,
        id: &NodeId,
        at: Snapshot,
        place: CardPlace<'_>,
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
        let (ahead, order) = match place {
            CardPlace::Counted(Some(settings)) => {
                let facts = self.card_facts_of_at(one, at).await?;
                self.card_place_now(id, &head, &facts, settings, at).await?
            }
            CardPlace::Counted(None) => {
                let facts = self.card_facts_of_at(one, at).await?;
                let ahead = DecisionsAhead::default();
                let order = self.card_place_at(&facts, &ahead, at).await?;
                (ahead, order)
            }
            CardPlace::NotShown => (DecisionsAhead::default(), BoardOrder::default()),
        };
        Ok(CardBoardRead::Card(Box::new(CardBoard {
            head,
            created: Arc::new(created),
            order: Arc::new(order),
            ahead,
        })))
    }

    /// The decisions `settings` holds that can change what the card `id`, whose
    /// facts are `card`, shows, and its place with them laid over the order. A
    /// decision moves its card from the column it sits in to the decided
    /// column and changes no other column, so three kinds can matter: one on
    /// this card, one on a card of a column it shows in (that card leaves it),
    /// and, when it shows in the decided column, any other (that card enters
    /// above it). Which card each open request is on is read first, ids and
    /// edges alone: the card its first `on` edge names, as the whole board's
    /// read places its decision. The decisions of the first two kinds are then
    /// read, and those of the third only when the card shows in the decided
    /// column.
    ///
    /// So the read fails where the whole board's read fails only on what it
    /// reads. When the card shows in the decided column, or `settings` cannot
    /// name that column (none is declared, or its row cannot be read), every
    /// pending decision is read: the first decided one asks for the column
    /// again and fails as the whole board's read does, and with none decided
    /// both reads stand. Otherwise a decision on a card of another column is
    /// never read: one whose row is corrupt, or whose request's edge names a
    /// card with no row, fails the whole board's read and not this one.
    ///
    /// # Errors
    /// As [`DecisionsAhead::read`] and [`card_place_at`](Self::card_place_at),
    /// for the decisions it reads.
    async fn card_place_now(
        &self,
        id: &NodeId,
        head: &WorkHead,
        card: &[hylla_storage::WorkCardFacts],
        settings: &SettingsDb,
        at: Snapshot,
    ) -> Result<(DecisionsAhead, BoardOrder), WorkError> {
        let mut open = OpenRequests::read(self, at).await?;
        let mut ahead = DecisionsAhead::default();
        let mut own = BTreeSet::from([id.clone()]);
        own.extend(card.iter().map(|fact| fact.id.clone()));
        let on_card = open.take_first_on(&own);
        ahead.add_requests(self, head, settings, on_card).await?;
        let columns = Self::card_columns(card, &ahead);
        let listed: Vec<String> = columns.iter().cloned().collect();
        let orders = self.card_orders_in_columns_at(&listed, at).await?;
        let beside: BTreeSet<NodeId> = orders.iter().map(|order| order.id.clone()).collect();
        let on_beside = open.take_first_on(&beside);
        ahead.add_requests(self, head, settings, on_beside).await?;
        if !open.is_empty() && !columns.is_empty() {
            // A column `settings` cannot name is unknown, whatever the reason:
            // every decision is read then, and fails as the whole board's read
            // fails on it.
            let done = match &ahead.column {
                Some(done) => Some(done.clone()),
                None => decided_column(settings).await.ok(),
            };
            let rest = open.take_rest_shown_in(&columns, done.as_deref());
            ahead.add_requests(self, head, settings, rest).await?;
        }
        let order = self
            .card_place_in(card, &columns, &orders, &ahead, at)
            .await?;
        Ok((ahead, order))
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
            hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
                hylla_storage_sqlite::StoreRole::Work,
            )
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
                    .card_board(id, CardPlace::Counted(None))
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
            .card_board(&s.free, CardPlace::Counted(None))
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
            .card_board(&s.free, CardPlace::NotShown)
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
            .card_board(&s.free, CardPlace::NotShown)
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
            .card_board(&s.archived, CardPlace::Counted(None))
            .await
            .expect("read")
        else {
            panic!("a card");
        };
        assert!(read.order.columns.is_empty(), "no column is read");
        assert_eq!(read.order.position("todo", &s.archived), None);
    }

    /// A decision ahead on `card` alone, which sends it to `done`.
    fn decided_on(card: &NodeId) -> crate::settings_request::DecisionsAhead {
        let question: NodeId =
            serde_json::from_value(serde_json::json!("asks-a-setting")).expect("a node id");
        let decided = crate::settings_request::DecidedAhead {
            question: question.clone(),
            card: card.clone(),
            asker: "builder-1".to_owned(),
            to: Vec::new(),
            answer_id: question.clone(),
            decision: hylla_settings::DecidedRequest {
                request: question.as_str().to_owned(),
                approved: true,
                comment: None,
                changed: 1,
                decided_at: "2026-12-01T10:00:00Z".to_owned(),
                recipients: None,
            },
            answer: String::new(),
            outcome: String::new(),
        };
        crate::settings_request::DecisionsAhead {
            by_question: [(question, decided)].into(),
            column: Some("done".to_owned()),
        }
    }

    /// A card's place reads the decided column only when the card shows
    /// there: a decision on the card itself sends it there, on top of the
    /// cards that column holds; a decision on another card of its column takes
    /// that card out, and the decided column's list then holds only the
    /// decided card, as no row of it was read; a decision on an archived card
    /// or on a run's card moves nothing, so no decided column is read.
    #[tokio::test]
    async fn the_decided_column_is_read_only_when_the_card_shows_there() {
        let s = seeded().await;
        let work = graph(&s.store).await;
        let settled = card(&work, "settled", "done").await.id;
        let at = work.high_water().await.expect("pin");
        let none = Vec::new();
        let cases = [
            (
                "a decision on the card sends it on top of the decided column",
                &s.free,
                &s.free,
                vec![
                    ("todo", vec![&s.step, &s.beside]),
                    ("done", vec![&s.free, &settled]),
                ],
            ),
            (
                "a decision on another card of its column takes that card out",
                &s.beside,
                &s.free,
                vec![("todo", vec![&s.step, &s.free]), ("done", vec![&s.beside])],
            ),
            (
                "a decision on an archived card",
                &s.archived,
                &s.archived,
                none.clone(),
            ),
            (
                "a decision on a run's card",
                &s.step,
                &s.step,
                vec![("todo", vec![&s.step, &s.free, &s.beside])],
            ),
        ];
        for (name, decided, read, expected) in cases {
            let facts = work
                .card_facts_of_at(std::slice::from_ref(read), at)
                .await
                .expect("facts");
            let order = work
                .card_place_at(&facts, &decided_on(decided), at)
                .await
                .expect("place");
            let expected: std::collections::BTreeMap<String, Vec<NodeId>> = expected
                .into_iter()
                .map(|(column, ids)| (column.to_owned(), ids.into_iter().cloned().collect()))
                .collect();
            assert_eq!(order.columns, expected, "{name}");
        }
    }

    /// The order around many cards reads the decided column only when one of
    /// them shows there, as one card's place does: each case gives the same
    /// order both ways, so no order row of a column that cannot move a card
    /// is read.
    #[tokio::test]
    async fn the_order_around_cards_reads_the_decided_column_as_one_cards_place_does() {
        let s = seeded().await;
        let work = graph(&s.store).await;
        card(&work, "settled", "done").await;
        let at = work.high_water().await.expect("pin");
        let cases = [
            ("a decision on the card", &s.free, &s.free),
            (
                "a decision on another card of its column",
                &s.beside,
                &s.free,
            ),
            ("a decision on an archived card", &s.archived, &s.archived),
            ("a decision on a run's card", &s.step, &s.step),
        ];
        for (name, decided, read) in cases {
            let facts = work
                .card_facts_of_at(std::slice::from_ref(read), at)
                .await
                .expect("facts");
            let ahead = decided_on(decided);
            let one = work.card_place_at(&facts, &ahead, at).await.expect("place");
            let (around, _) = work
                .board_places_around_at(&facts, &ahead, at)
                .await
                .expect("around");
            assert_eq!(around.columns, one.columns, "{name}");
        }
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
                .card_board(id, CardPlace::Counted(None))
                .await
                .expect("read")
            else {
                panic!("{name}: a card");
            };
            assert_eq!(read.head.rows.contains_key(&s.run), holds_run, "{name}");
        }
    }
}
