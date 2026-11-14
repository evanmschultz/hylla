//! A card's place in its column on a board read. Every read gives `saved_order_index`,
//! from its column's one saved-order row and the card's own activity, and reads no other
//! card. `position` counts the place, which reads every card in the column, so a read
//! gives it only when it asks with `include_position: true`.

use super::*;

/// Whether a read counts each card's place, as its `include_position` asks.
#[derive(Clone, Copy)]
pub(super) struct Places(bool);

/// What a read knows of where its cards sit: "Your order" when it counted places, and
/// the saved orders of its cards' own columns either way.
pub(super) struct Placed {
    order: Option<hylla_work::BoardOrder>,
    saved: hylla_work::SavedOrders,
}

/// One card's place as a reply gives it.
#[derive(Clone, Copy, Default)]
pub(super) struct CardPlace {
    /// Its counted place, when the read counted places.
    pub(super) position: Option<usize>,
    /// Its index in its column's saved order, while that order keeps it.
    pub(super) saved_order_index: Option<usize>,
}

impl Places {
    /// What `include_position` asks: only `true` counts places.
    pub(super) fn asked(include_position: Option<bool>) -> Self {
        Self(include_position == Some(true))
    }

    /// Where `cards` sit at `at`, with `ahead` laid over the order. Each touched
    /// column's saved-order row is read once, whatever the number of cards; only when
    /// places are asked is every card in those columns read too.
    ///
    /// # Errors
    /// As [`WorkGraph::board_places_around_at`], and a malformed order row.
    pub(super) async fn around(
        self,
        work: &WorkGraph,
        cards: &[hylla_storage::WorkCardFacts],
        ahead: &DecisionsAhead,
        at: Snapshot,
    ) -> Result<Placed, WorkError> {
        if self.0 {
            let (order, saved) = work.board_places_around_at(cards, ahead, at).await?;
            return Ok(Placed {
                order: Some(order),
                saved,
            });
        }
        let columns: BTreeSet<String> = cards
            .iter()
            .filter(|fact| !fact.archived)
            .filter_map(|fact| fact.column.clone())
            .collect();
        let saved = if columns.is_empty() {
            hylla_work::SavedOrders::default()
        } else {
            let columns: Vec<String> = columns.into_iter().collect();
            work.column_orders_head_at(&columns, at)
                .await?
                .saved_orders(None)?
        };
        Ok(Placed { order: None, saved })
    }

    /// "Your order" of the whole board's `head`, with `ahead` laid over it, when places
    /// are asked; nothing is counted otherwise. No saved order is read yet:
    /// [`Placed::with_saved`] reads those the reply needs. `created` holds each card's
    /// first version.
    ///
    /// # Errors
    /// As [`WorkHead::board_order`] and [`DecisionsAhead::reorder`].
    pub(super) fn whole(
        self,
        head: &WorkHead,
        created: &std::collections::BTreeMap<NodeId, hylla_work::WorkNodeVersion>,
        ahead: &DecisionsAhead,
    ) -> Result<Placed, WorkError> {
        let order = if self.0 {
            let mut order = head.board_order(created)?;
            ahead.reorder(head, &mut order)?;
            Some(order)
        } else {
            None
        };
        let saved = hylla_work::SavedOrders::default();
        Ok(Placed { order, saved })
    }
}

impl Placed {
    /// The same places, with the saved orders of `columns` read from the whole board's
    /// `head`, and no other column's.
    ///
    /// # Errors
    /// A malformed order row of one of `columns`.
    pub(super) fn with_saved(
        self,
        head: &WorkHead,
        columns: &BTreeSet<String>,
    ) -> Result<Self, WorkError> {
        let saved = head.saved_orders(Some(columns))?;
        Ok(Self { saved, ..self })
    }

    /// "Your order", when the read counted places.
    pub(super) fn order(&self) -> Option<&hylla_work::BoardOrder> {
        self.order.as_ref()
    }

    /// The place of the card `fact` describes.
    pub(super) fn of_fact(&self, fact: &hylla_storage::WorkCardFacts) -> CardPlace {
        CardPlace {
            position: place_of(self.order(), fact.column.as_deref(), &fact.id),
            saved_order_index: self.saved.index_of_fact(fact),
        }
    }

    /// The place of `card` in the whole board's `head`; `created` is its first write.
    ///
    /// # Errors
    /// A thread row missing or malformed.
    pub(super) fn of_card(
        &self,
        head: &WorkHead,
        card: &hylla_work::WorkNode,
        created: Snapshot,
    ) -> Result<CardPlace, WorkError> {
        let saved_order_index = match card.column.as_deref() {
            Some(column) if !card.archived => self.saved.index_of(
                column,
                &card.id,
                card.pinned,
                head.active_at(&card.id, created)?,
            ),
            _ => None,
        };
        Ok(CardPlace {
            position: place_of(self.order(), card.column.as_deref(), &card.id),
            saved_order_index,
        })
    }
}

/// The own columns of the cards that are not archived: the columns whose saved orders a
/// reply of them needs.
pub(super) fn own_columns<'a>(
    cards: impl IntoIterator<Item = &'a hylla_work::WorkNode>,
) -> BTreeSet<String> {
    cards
        .into_iter()
        .filter(|card| !card.archived)
        .filter_map(|card| card.column.clone())
        .collect()
}

/// Where card `id` sits in `column` by `order`, counted from the top. `None` when the
/// read counted no places, or the card has no column.
fn place_of(
    order: Option<&hylla_work::BoardOrder>,
    column: Option<&str>,
    id: &NodeId,
) -> Option<usize> {
    order
        .zip(column)
        .and_then(|(order, column)| order.position(column, id))
}

/// `view`, card `id`, as it reads with the decisions in `ahead`: each decided request
/// answered, and a board card's body the outcome, in the column the answer's write gives
/// it, and its place there when `placed` counted places. A card the decision moves keeps
/// no `saved_order_index`: it sits on top of its new column's unpinned cards, which only
/// `position` shows. `settings.db` is the truth about a decision, so an agent reads it as
/// the person's screens do. True when a decision was laid on it.
pub(super) fn lay_decisions(
    view: &mut CardDto,
    id: &NodeId,
    ahead: &DecisionsAhead,
    placed: &Placed,
) -> bool {
    let Some(latest) = ahead.on_card(id) else {
        return false;
    };
    for decided in ahead.by_question.values().filter(|d| d.card == *id) {
        let Some(question) = view
            .questions
            .iter_mut()
            .find(|q| q.node_id == decided.question.as_str() && q.answers.is_empty())
        else {
            continue;
        };
        question.answers.push(WorkEntryDto {
            node_id: decided.answer_id.to_string(),
            kind: "answer".to_owned(),
            label: None,
            notify: Some(true),
            change: None,
            author: hylla_work::DEVELOPER.to_owned(),
            body: decided.answer.clone(),
            escalated: false,
            to: decided.to.clone(),
            sent_at: Some(decided.decision.decided_at.clone()),
            attachments: Vec::new(),
            links: Vec::new(),
        });
        question.open = false;
    }
    view.counts.open_questions = view.questions.iter().filter(|q| q.open).count();
    if view.column.is_some() {
        view.body.clone_from(&latest.outcome);
        let held = view.column.take();
        view.column = ahead.column_of(id, held.as_deref()).map(str::to_owned);
        if view.column != held {
            view.saved_order_index = None;
        }
        let place = place_of(placed.order(), view.column.as_deref(), id);
        view.position = place.filter(|_| !view.archived);
    }
    true
}
