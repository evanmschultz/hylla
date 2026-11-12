//! The whole work graph as it stood at one write, read in a few statements.
//!
//! A reader that walks the graph node by node pays one storage call per node
//! and per edge it follows, and a write landing between two of those calls
//! shows it half a change. [`WorkGraph::head`] reads every open row and edge at
//! one pinned snapshot instead, and the walk then runs in memory.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::sync::Arc;

use futures::TryStreamExt;
use hylla_model::{
    Edge, EdgeQuery, Node, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot, SnapshotPredicate,
};
use hylla_storage::{StorageError, WorkCardSelection};

use super::{
    Place, Receipt, Sight, WorkEdge, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind,
    WorkNodeVersion, decode, receipt_from,
};
use crate::Reader;

type QuestionWordResult = Result<(Option<String>, String), Arc<WorkError>>;

/// Every work node and edge open at one snapshot.
///
/// Rows are decoded when asked for, so a malformed row fails only the reader
/// that reaches it, as it would on a read of that node alone.
///
/// The row and edge maps are shared between clones and copied only when a
/// clone is moved forward, so handing a held board to each reader costs no
/// copy of the board.
#[derive(Clone)]
pub struct WorkHead {
    at: Snapshot,
    scope: Scope,
    rows: Arc<HashMap<NodeId, Arc<Node>>>,
    from: Arc<HashMap<NodeId, Vec<Arc<Edge>>>>,
    into: Arc<HashMap<NodeId, Vec<Arc<Edge>>>>,
    decode_calls: Arc<std::sync::atomic::AtomicU64>,
    decoded: Arc<HashMap<NodeId, Arc<std::sync::OnceLock<WorkNode>>>>,
    storage: Arc<dyn hylla_storage::Storage>,
    question_words: HashMap<(NodeId, NodeId), QuestionWordResult>,
    delivery_candidates: Option<std::collections::HashSet<NodeId>>,
}

/// What writes changed between a view's pin and the pin it moves to.
struct Delta {
    /// Rows opened, earliest first, including any closed again by then.
    opened_nodes: Vec<Node>,
    closed_nodes: Vec<Node>,
    opened_edges: Vec<Edge>,
    closed_edges: Vec<Edge>,
}

impl Delta {
    /// Every node a row or edge here names.
    fn touched_ids(&self) -> std::collections::HashSet<NodeId> {
        self.opened_nodes
            .iter()
            .chain(&self.closed_nodes)
            .map(|row| row.core.id.clone())
            .chain(
                self.opened_edges
                    .iter()
                    .chain(&self.closed_edges)
                    .flat_map(|edge| [edge.from.clone(), edge.to.clone()]),
            )
            .collect()
    }
}

enum QuestionWords {
    Ready((Option<String>, String)),
    Historical(Snapshot),
}

impl WorkHead {
    /// Advances a retained view without fetching rows already held at its pin.
    ///
    /// # Errors
    /// Storage failure. The view stays unchanged if any read fails.
    pub async fn refresh(&mut self, work: &WorkGraph, at: Snapshot) -> Result<usize, WorkError> {
        self.refresh_seeing(work, at, |_, _| {}).await
    }

    /// As [`refresh`](Self::refresh), and shows `seen` the view as it stood
    /// and every row and edge opened or closed since, before the view moves:
    /// a node made and changed between two refreshes is there with its first
    /// version, and a node deleted still has the edges that placed it.
    async fn refresh_seeing(
        &mut self,
        work: &WorkGraph,
        at: Snapshot,
        seen: impl FnOnce(&Self, &Delta),
    ) -> Result<usize, WorkError> {
        let since = self.at;
        if at <= since {
            return Ok(0);
        }
        if self.delivery_candidates.is_some() {
            return Err(WorkError::RecipientViewRefreshUnsupported);
        }
        let mut opened_nodes: Vec<Node> = work
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                snapshot: Some(SnapshotPredicate::After(since)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        let closed_nodes: Vec<Node> = work
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                snapshot: Some(SnapshotPredicate::ClosedAfter(since)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        let opened_edges: Vec<Edge> = work
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                snapshot: Some(SnapshotPredicate::After(since)),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        let closed_edges: Vec<Edge> = work
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                snapshot: Some(SnapshotPredicate::ClosedAfter(since)),
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        let read =
            opened_nodes.len() + closed_nodes.len() + opened_edges.len() + closed_edges.len();
        // Rows a write landing during the reads opened or closed past `at`
        // belong to the next move, not this one.
        opened_nodes.retain(|row| row.version.version_start <= at);
        opened_nodes.sort_by_key(|row| row.version.version_start);
        let delta = Delta {
            opened_nodes,
            closed_nodes: closed_nodes
                .into_iter()
                .filter(|row| row.version.version_end.is_some_and(|end| end <= at))
                .collect(),
            opened_edges: opened_edges
                .into_iter()
                .filter(|edge| edge.version.version_start <= at)
                .collect(),
            closed_edges: closed_edges
                .into_iter()
                .filter(|edge| edge.version.version_end.is_some_and(|end| end <= at))
                .collect(),
        };
        seen(self, &delta);
        let Delta {
            opened_nodes,
            closed_nodes,
            opened_edges,
            closed_edges,
        } = delta;
        let rows = Arc::make_mut(&mut self.rows);
        let decoded = Arc::make_mut(&mut self.decoded);
        for row in closed_nodes {
            if rows
                .get(&row.core.id)
                .is_some_and(|held| held.version.version_start == row.version.version_start)
            {
                rows.remove(&row.core.id);
                decoded.remove(&row.core.id);
            }
        }
        for row in opened_nodes
            .into_iter()
            .filter(|row| row.version.version_end.is_none_or(|end| end > at))
        {
            decoded.insert(row.core.id.clone(), Arc::new(std::sync::OnceLock::new()));
            rows.insert(row.core.id.clone(), Arc::new(row));
        }
        let from = Arc::make_mut(&mut self.from);
        let into = Arc::make_mut(&mut self.into);
        for edge in closed_edges {
            let same = |held: &Edge| {
                held.from == edge.from
                    && held.to == edge.to
                    && held.edge_family == edge.edge_family
                    && held.relation_kind == edge.relation_kind
                    && held.algo_provenance == edge.algo_provenance
                    && held.span == edge.span
                    && held.version.version_start == edge.version.version_start
            };
            if let Some(edges) = from.get_mut(&edge.from) {
                edges.retain(|held| !same(held));
            }
            if let Some(edges) = into.get_mut(&edge.to) {
                edges.retain(|held| !same(held));
            }
        }
        for edge in opened_edges
            .into_iter()
            .filter(|edge| edge.version.version_end.is_none_or(|end| end > at))
        {
            let edge = Arc::new(edge);
            into.entry(edge.to.clone())
                .or_default()
                .push(Arc::clone(&edge));
            from.entry(edge.from.clone()).or_default().push(edge);
        }
        self.question_words.clear();
        self.at = at;
        Ok(read)
    }

    /// The snapshot this view is pinned at: the latest write it includes.
    #[must_use]
    pub fn at(&self) -> Snapshot {
        self.at
    }

    fn row(&self, id: &NodeId) -> Result<&Node, WorkError> {
        self.rows.get(id).map(Arc::as_ref).ok_or_else(|| {
            WorkError::Storage(StorageError::NodeNotFound {
                scope: self.scope.clone(),
                id: id.clone(),
            })
        })
    }

    /// The stored row of `id`, undecoded.
    pub(crate) fn row_of(&self, id: &NodeId) -> Result<&Node, WorkError> {
        self.row(id)
    }

    /// Whether `id` has a row open here.
    #[must_use]
    pub fn ids_contains(&self, id: &NodeId) -> bool {
        self.rows.contains_key(id)
    }

    /// How many rows are open here, of every kind.
    pub(crate) fn row_count(&self) -> usize {
        self.rows.len()
    }

    /// Every edge this view read.
    pub(crate) fn edge_count(&self) -> usize {
        self.from.values().map(Vec::len).sum()
    }

    /// The ids of every node of `kind`, in id order.
    #[must_use]
    pub fn ids_of(&self, kind: WorkNodeKind) -> Vec<NodeId> {
        let mut ids: Vec<NodeId> = self
            .rows
            .values()
            .filter(|row| row.core.kind.as_str() == kind.as_str())
            .map(|row| row.core.id.clone())
            .collect();
        ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        ids
    }

    /// Context rows do not become delivery candidates merely by being linked.
    #[must_use]
    pub fn is_delivery_candidate(&self, id: &NodeId) -> bool {
        self.delivery_candidates
            .as_ref()
            .is_none_or(|ids| ids.contains(id))
    }

    /// `id` with the window it has been current for.
    ///
    /// # Errors
    /// [`StorageError::NodeNotFound`] for an id with no row open here, or a
    /// malformed row.
    pub fn version(&self, id: &NodeId) -> Result<WorkNodeVersion, WorkError> {
        let row = self.row(id)?;
        Ok(WorkNodeVersion {
            node: decode(row)?,
            window: row.version,
        })
    }

    /// `id` as it reads here.
    ///
    /// # Errors
    /// As [`version`](Self::version).
    pub fn node(&self, id: &NodeId) -> Result<WorkNode, WorkError> {
        self.node_ref(id).cloned()
    }

    /// Borrows a decoded immutable version without copying its payload.
    ///
    /// # Errors
    /// Missing or malformed row.
    pub fn node_ref(&self, id: &NodeId) -> Result<&WorkNode, WorkError> {
        let row = self.row(id)?;
        let slot = self.decoded.get(id).ok_or_else(|| WorkError::Corrupt {
            id: id.clone(),
            reason: "stored row has no decode slot".to_owned(),
        })?;
        if slot.get().is_none() {
            self.decode_calls
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let node = decode(row)?;
            // Concurrent readers can decode the same immutable version; either value is identical.
            let _ = slot.set(node);
        }
        slot.get().ok_or_else(|| WorkError::Corrupt {
            id: id.clone(),
            reason: "decoded row was not retained".to_owned(),
        })
    }

    /// Payload decoding calls across this view and its retained clones.
    #[must_use]
    pub fn decode_count(&self) -> u64 {
        self.decode_calls.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// How a re-parent line names the card `id` to a reader, for
    /// [`WorkNode::words`]: only as [`PRIVATE_CARD`](crate::PRIVATE_CARD)
    /// unless the reader `sees` it, else by its title here
    /// ([`quoted`](crate::quoted)), or as
    /// [`REMOVED_CARD`](crate::REMOVED_CARD) once it has no open row.
    ///
    /// # Errors
    /// A malformed row.
    pub fn line_name(&self, id: &NodeId, sees: bool) -> Result<String, WorkError> {
        if !sees {
            return Ok(crate::PRIVATE_CARD.to_owned());
        }
        match self.rows.get(id) {
            None => Ok(crate::REMOVED_CARD.to_owned()),
            Some(row) => Ok(crate::quoted(
                decode(row)?.title.as_deref().unwrap_or_default(),
            )),
        }
    }

    /// The key `id` was created from, as stored.
    ///
    /// # Errors
    /// [`StorageError::NodeNotFound`] for an id with no row open here.
    pub fn key(&self, id: &NodeId) -> Result<&str, WorkError> {
        Ok(self.row(id)?.core.name.as_str())
    }

    /// `id`'s outgoing edges.
    ///
    /// # Errors
    /// An edge of a kind the work graph does not write.
    pub fn edges_from(&self, id: &NodeId) -> Result<Vec<WorkEdge>, WorkError> {
        self.from
            .get(id)
            .map_or(&[][..], Vec::as_slice)
            .iter()
            .map(|e| {
                let kind = e
                    .relation_kind
                    .as_deref()
                    .and_then(WorkEdgeKind::from_token)
                    .ok_or_else(|| WorkError::Corrupt {
                        id: e.from.clone(),
                        reason: format!("unknown edge kind {:?}", e.relation_kind),
                    })?;
                Ok(WorkEdge {
                    from: e.from.clone(),
                    kind,
                    to: e.to.clone(),
                })
            })
            .collect()
    }

    /// Automatic questions use current card words while open and answer-time words once answered.
    ///
    /// Explicit questions preserve their own words. A reader may not see a
    /// card version written while its column was the person's alone, so one
    /// answered in such a version shows the card's current visible words.
    ///
    /// # Errors
    /// A missing or malformed question, card or edge.
    pub async fn card_question_words(
        &self,
        sight: &Sight,
        question: &WorkNode,
        card: &NodeId,
    ) -> Result<(Option<String>, String), WorkError> {
        if let Some(words) = self
            .question_words
            .get(&(question.id.clone(), card.clone()))
        {
            return words.clone().map_err(|source| WorkError::QuestionRead {
                question: question.id.clone(),
                source,
            });
        }
        match self.question_word_source(&question.id, card)? {
            QuestionWords::Ready(words) => Ok(words),
            QuestionWords::Historical(at) => {
                let row = self.storage.get_node_at(&self.scope, card, at).await?;
                let shown = decode(&row)?;
                if !sight.sees_place(Place::Card {
                    column: shown.column.as_deref(),
                }) {
                    return self.current_question_words(card);
                }
                // The person wrote this text and may read it; an agent may not
                // (DL-574 item 3).
                if sight.reader() == Reader::Agent && self.private_era_text_at(card, at).await? {
                    return self.current_question_words(card);
                }
                let (title, body) = super::card_question_text(shown.title.as_deref(), &shown.body)?;
                Ok((Some(title), body))
            }
        }
    }

    /// The words an automatic question shows while its card is what the
    /// reader sees now.
    ///
    /// # Errors
    /// A missing or malformed card.
    fn current_question_words(&self, card: &NodeId) -> Result<(Option<String>, String), WorkError> {
        let current = self.version(card)?;
        let (title, body) =
            super::card_question_text(current.node.title.as_deref(), &current.node.body)?;
        Ok((Some(title), body))
    }

    /// Whether the card's title or text, as they read at `at`, was last put
    /// there by a write made while the card's column was the person's alone:
    /// the write's own thread line carries the fixed words as its mark
    /// (DL-574 item 3). The title an agent would read at `at` is exactly what
    /// the last title-changing write put there, and the text what the last
    /// text-changing write did, so those writes' marks decide; a write that
    /// changed no text decides nothing.
    ///
    /// # Errors
    /// Storage failure, a malformed line, or a line whose row is gone.
    async fn private_era_text_at(&self, card: &NodeId, at: Snapshot) -> Result<bool, WorkError> {
        let edges: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                std::slice::from_ref(card),
                true,
                &[WorkEdgeKind::On.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        let mut ids: Vec<NodeId> = edges.iter().map(|edge| edge.from.clone()).collect();
        ids.sort();
        ids.dedup();
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, &ids, at)
            .try_collect()
            .await?;
        let mut seen: BTreeSet<NodeId> = BTreeSet::new();
        // The last write at or before `at` that changed the title, and the
        // last that changed the text, each with whether its line is marked.
        let mut title: Option<(Snapshot, bool)> = None;
        let mut body: Option<(Snapshot, bool)> = None;
        let keep = |kept: &mut Option<(Snapshot, bool)>, start: Snapshot, marked: bool| {
            // One write leaves one line; were there two, the marked one wins,
            // so a tie never shows what a mark hides.
            let later = kept
                .as_ref()
                .is_none_or(|(was, was_marked)| start > *was || (start == *was && !was_marked));
            if later {
                *kept = Some((start, marked));
            }
        };
        for row in rows {
            seen.insert(row.core.id.clone());
            let start = row.version.version_start;
            let line = decode(&row)?;
            let Some(super::BoardChange::Edited {
                title: changed_title,
                body: changed_body,
            }) = line.change
            else {
                continue;
            };
            let marked = [
                crate::PRIVATE_TITLE_WORDS,
                crate::PRIVATE_TITLE_AND_TEXT_WORDS,
                crate::PRIVATE_TEXT_WORDS,
            ]
            .contains(&line.body.as_str());
            if changed_title {
                keep(&mut title, start, marked);
            }
            if changed_body {
                keep(&mut body, start, marked);
            }
        }
        if let Some(id) = ids.iter().find(|id| !seen.contains(*id)) {
            return Err(WorkError::Corrupt {
                id: id.clone(),
                reason: "thread line has no row at the pin".to_owned(),
            });
        }
        Ok(title.is_some_and(|(_, marked)| marked) || body.is_some_and(|(_, marked)| marked))
    }

    /// A question's own words, or `None` when its causing card supplies them.
    fn explicit_question_words(
        &self,
        question: &NodeId,
        card: &NodeId,
    ) -> Result<Option<(Option<String>, String)>, WorkError> {
        let node = self.node(question)?;
        let edges = self.edges_from(question)?;
        let causes: Vec<_> = edges
            .iter()
            .filter(|edge| edge.kind == WorkEdgeKind::CausedBy)
            .collect();
        if causes.len() > 1 {
            return Err(WorkError::Corrupt {
                id: question.clone(),
                reason: "question has more than one cause".into(),
            });
        }
        if !causes.first().is_some_and(|cause| cause.to == *card) {
            return Ok(Some((node.title, node.body)));
        }
        if !edges
            .iter()
            .any(|edge| edge.kind == WorkEdgeKind::On && edge.to == *card)
        {
            return Err(WorkError::Corrupt {
                id: question.clone(),
                reason: "automatic question is not on its causing card".into(),
            });
        }
        Ok(None)
    }

    fn question_word_source(
        &self,
        question: &NodeId,
        card: &NodeId,
    ) -> Result<QuestionWords, WorkError> {
        if let Some(words) = self.explicit_question_words(question, card)? {
            return Ok(QuestionWords::Ready(words));
        }
        let current = self.version(card)?;
        let mut answered = None;
        for answer in self.sources_into(question, WorkEdgeKind::Answers) {
            let at = self.version(&answer)?.window.version_start;
            answered = Some(answered.map_or(at, |prior: Snapshot| prior.min(at)));
        }
        if let Some(at) = answered.filter(|at| current.window.version_start >= *at) {
            // Integer half-open windows make S - 1 the exact state before all rows in write S.
            let before = at
                .value()
                .checked_sub(1)
                .filter(|value| *value >= 0)
                .ok_or_else(|| WorkError::Corrupt {
                    id: question.clone(),
                    reason: "answer has no preceding snapshot".into(),
                })?;
            return Ok(QuestionWords::Historical(Snapshot::new(before)));
        }
        let (title, body) =
            super::card_question_text(current.node.title.as_deref(), &current.node.body)?;
        Ok(QuestionWords::Ready((Some(title), body)))
    }

    /// Prepares the discussions on only the cards this reader reaches.
    pub async fn prepare_card_question_words(
        &mut self,
        sight: &Sight,
        cards: &[NodeId],
    ) -> Result<(), WorkError> {
        let mut pairs = Vec::new();
        for card in cards {
            for question in self.sources_into(card, WorkEdgeKind::On) {
                if WorkNodeKind::of_id(&question) == Some(WorkNodeKind::Question) {
                    pairs.push((question, card.clone()));
                }
            }
        }
        self.prepare_question_words(sight, &pairs).await
    }

    /// Prepares only the question/card pairs this reader will show, retaining each failure on its pair.
    pub async fn prepare_question_words(
        &mut self,
        sight: &Sight,
        pairs: &[(NodeId, NodeId)],
    ) -> Result<(), WorkError> {
        let mut pending = Vec::new();
        let mut pins = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for (question, card) in pairs {
            let key = (question.clone(), card.clone());
            if self.question_words.contains_key(&key) || !seen.insert(key.clone()) {
                continue;
            }
            match self.question_word_source(question, card) {
                Ok(QuestionWords::Historical(at)) => {
                    pins.push((card.clone(), at));
                    pending.push(key);
                }
                Ok(QuestionWords::Ready(words)) => {
                    self.question_words.insert(key, Ok(words));
                }
                Err(error) => {
                    self.question_words.insert(key, Err(Arc::new(error)));
                }
            }
        }
        if !pins.is_empty() {
            let rows = match self.storage.get_node_pairs(&self.scope, &pins).await {
                Ok(rows) => rows,
                Err(error) => {
                    let error = Arc::new(WorkError::from(error));
                    for key in pending {
                        self.question_words.insert(key, Err(Arc::clone(&error)));
                    }
                    return Ok(());
                }
            };
            if rows.len() != pending.len() {
                return Err(WorkError::Corrupt {
                    id: pending[0].0.clone(),
                    reason: "historical batch omitted requested pairs".into(),
                });
            }
            for ((key, row), (_, at)) in pending.into_iter().zip(rows).zip(pins) {
                let words = match row.map_err(WorkError::from).and_then(|row| decode(&row)) {
                    Err(error) => Err(error),
                    Ok(shown) => {
                        if !sight.sees_place(Place::Card {
                            column: shown.column.as_deref(),
                        }) {
                            self.current_question_words(&key.1)
                        } else if sight.reader() == Reader::Agent {
                            match self.private_era_text_at(&key.1, at).await {
                                Ok(true) => self.current_question_words(&key.1),
                                Ok(false) => {
                                    super::card_question_text(shown.title.as_deref(), &shown.body)
                                        .map(|(title, body)| (Some(title), body))
                                }
                                Err(error) => Err(error),
                            }
                        } else {
                            super::card_question_text(shown.title.as_deref(), &shown.body)
                                .map(|(title, body)| (Some(title), body))
                        }
                    }
                };
                self.question_words.insert(key, words.map_err(Arc::new));
            }
        }
        Ok(())
    }

    /// The sources of `kind` edges into `to`, in the order they were added.
    #[must_use]
    pub fn sources_into(&self, to: &NodeId, kind: WorkEdgeKind) -> Vec<NodeId> {
        added_order(
            self.into
                .get(to)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .filter(|e| e.relation_kind.as_deref() == Some(kind.as_str()))
                .map(Arc::as_ref),
        )
    }

    /// The attachments on `target`, in the order they were attached.
    ///
    /// # Errors
    /// An attachment edge from a node with no open row, or a malformed row.
    pub fn attachments_of(&self, target: &NodeId) -> Result<Vec<WorkNode>, WorkError> {
        self.sources_into(target, WorkEdgeKind::AttachedTo)
            .iter()
            .map(|id| self.node(id))
            .collect()
    }

    /// The attachment the attachment `id` is a marked copy of, if it is one.
    ///
    /// # Errors
    /// An edge of a kind the work graph does not write, or a copy whose
    /// original has no open row here.
    pub fn copy_of(&self, id: &NodeId) -> Result<Option<WorkNode>, WorkError> {
        self.edges_from(id)?
            .into_iter()
            .find(|e| e.kind == WorkEdgeKind::CopyOf)
            .map(|e| self.node(&e.to))
            .transpose()
    }

    /// The receipts on `item`, in the order they were written.
    ///
    /// # Errors
    /// A receipt edge from a node with no open row, or a malformed row.
    pub fn receipts_of(&self, item: &NodeId) -> Result<Vec<Receipt>, WorkError> {
        self.sources_into(item, WorkEdgeKind::ReceiptOf)
            .iter()
            .map(|id| receipt_from(item, self.node(id)?))
            .collect()
    }

    /// How many rows the read behind this view returned, nodes and edges: what
    /// one look at the whole board costs.
    #[must_use]
    pub fn rows_read(&self) -> usize {
        self.rows.len() + self.from.values().map(Vec::len).sum::<usize>()
    }

    /// The order node of `column` here, if the person ever ordered it.
    ///
    /// # Errors
    /// A malformed order row.
    pub fn order_node(&self, column: &str) -> Result<Option<WorkNode>, WorkError> {
        for id in self.ids_of(WorkNodeKind::Order) {
            let node = self.node(&id)?;
            if node.body == column {
                return Ok(Some(node));
            }
        }
        Ok(None)
    }

    /// The column card `id` sits in: its own, or for a run's card the one its
    /// body holds. `None` for a card on no column.
    ///
    /// # Errors
    /// A missing or malformed row, or an edge of a kind the graph does not
    /// write.
    pub fn column_of(&self, id: &NodeId) -> Result<Option<String>, WorkError> {
        let card = self.node_ref(id)?;
        if card.column.is_some() {
            return Ok(card.column.clone());
        }
        let step = self
            .edges_from(id)?
            .iter()
            .any(|e| e.kind == WorkEdgeKind::StepOf);
        Ok(step.then(|| card.body.clone()))
    }

    /// The latest write to card `id` or to its thread: an edit, a move, a
    /// pin, a comment, a question, an answer or an outcome (DL-616 item 1).
    /// Files attached later do not count, as the board's own `updated_seq`
    /// does not count them. `created` is the card's first write.
    ///
    /// # Errors
    /// A thread row missing or malformed.
    pub fn active_at(&self, id: &NodeId, created: Snapshot) -> Result<Snapshot, WorkError> {
        let mut active = created.max(self.row(id)?.version.version_start);
        for from in self.sources_into(id, WorkEdgeKind::On) {
            active = active.max(self.row(&from)?.version.version_start);
            for answer in self.sources_into(&from, WorkEdgeKind::Answers) {
                active = active.max(self.row(&answer)?.version.version_start);
            }
        }
        Ok(active)
    }

    /// The latest write that changed card `id` or its thread: the card's own
    /// current version, and every comment, question, outcome and answer on
    /// it. What every board reader reports as a card's `updated_seq`, so the
    /// desktop, the phone and MCP agree on what "changed since" means.
    ///
    /// # Errors
    /// A missing or malformed row.
    pub fn thread_latest(&self, id: &NodeId) -> Result<Snapshot, WorkError> {
        let mut latest = self.row(id)?.version.version_start;
        for from in self.sources_into(id, WorkEdgeKind::On) {
            latest = latest.max(self.row(&from)?.version.version_start);
            for answer in self.sources_into(&from, WorkEdgeKind::Answers) {
                latest = latest.max(self.row(&answer)?.version.version_start);
            }
        }
        Ok(latest)
    }

    /// The latest write that changed anything a board shows for card `id`:
    /// [`thread_latest`](Self::thread_latest), and also every file attached to
    /// the card or to an entry of its thread, and every receipt on them. A
    /// reader that holds what it saw at `s` has missed a change to this card
    /// exactly when this is after `s`.
    ///
    /// # Errors
    /// A missing or malformed row.
    pub fn card_touched(&self, id: &NodeId) -> Result<Snapshot, WorkError> {
        let mut latest = self.own_touched(id)?;
        for from in self.sources_into(id, WorkEdgeKind::On) {
            latest = latest.max(self.item_touched(&from)?);
        }
        Ok(latest)
    }

    /// The latest write that changed thread entry `item` as a board shows
    /// it: the entry itself, its files and receipts, and for a question each
    /// answer with its own files and receipts.
    ///
    /// # Errors
    /// A missing or malformed row.
    pub fn item_touched(&self, item: &NodeId) -> Result<Snapshot, WorkError> {
        let mut latest = self.own_touched(item)?;
        for answer in self.sources_into(item, WorkEdgeKind::Answers) {
            latest = latest.max(self.own_touched(&answer)?);
        }
        Ok(latest)
    }

    /// `id`'s own version, and the files and receipts hung on it.
    fn own_touched(&self, id: &NodeId) -> Result<Snapshot, WorkError> {
        let mut latest = self.row(id)?.version.version_start;
        for kind in [WorkEdgeKind::AttachedTo, WorkEdgeKind::ReceiptOf] {
            for source in self.sources_into(id, kind) {
                latest = latest.max(self.row(&source)?.version.version_start);
            }
        }
        Ok(latest)
    }

    /// "Your order" (DL-574 item 2) for every column, and the archived cards
    /// newest-archived first.
    ///
    /// The board follows activity (DL-616 item 1, DL-619 items 2-3). In each
    /// column, pinned cards come first, the latest activity first among them;
    /// then every card with activity since the person last put the column in
    /// order, the latest first: a new card, a comment, an answer or any other
    /// change brings a card back to the top, however it was placed; then the
    /// cards in the order the person put them. `created` holds each card's
    /// first version.
    ///
    /// # Errors
    /// A card with no first version in `created`, or a malformed row.
    pub fn board_order(
        &self,
        created: &BTreeMap<NodeId, WorkNodeVersion>,
    ) -> Result<BoardOrder, WorkError> {
        let mut facts = Vec::new();
        for id in self.ids_of(WorkNodeKind::Card) {
            if let Some(fact) = self.card_fact(&id, created)? {
                facts.push(fact);
            }
        }
        self.board_order_from_facts(&facts)
    }

    /// What ordering needs of card `id`: `None` for a card on no column.
    fn card_fact(
        &self,
        id: &NodeId,
        created: &BTreeMap<NodeId, WorkNodeVersion>,
    ) -> Result<Option<hylla_storage::WorkCardFacts>, WorkError> {
        let Some(column) = self.column_of(id)? else {
            return Ok(None);
        };
        let node = self.node_ref(id)?;
        let start = self.row(id)?.version.version_start;
        let first = if node.archived {
            start
        } else {
            created
                .get(id)
                .ok_or_else(|| WorkError::Corrupt {
                    id: id.clone(),
                    reason: "card at HEAD has no first version".to_owned(),
                })?
                .window
                .version_start
        };
        let active = if node.archived {
            first
        } else {
            self.active_at(id, first)?
        };
        Ok(Some(hylla_storage::WorkCardFacts {
            key: self.key(id)?.to_owned(),
            archived: node.archived,
            pinned: node.pinned,
            id: id.clone(),
            column: Some(column),
            step_column: None,
            current_start: start,
            first_start: first,
            thread_latest: active,
        }))
    }

    /// The card whose board entry shows node `id`: the card itself, the card
    /// a thread entry is on, or the card of what a file or receipt hangs on.
    /// `None` for a node this view places on no card.
    fn shown_on(&self, id: &NodeId) -> Option<NodeId> {
        let mut at = id.clone();
        // A receipt on an answer to a question on a card is the longest
        // path a board shows; a cycle the store never writes ends here too.
        for _ in 0..8 {
            let through = match WorkNodeKind::of_id(&at)? {
                WorkNodeKind::Card => return Some(at),
                WorkNodeKind::Answer => WorkEdgeKind::Answers,
                WorkNodeKind::Attachment => WorkEdgeKind::AttachedTo,
                WorkNodeKind::Receipt => WorkEdgeKind::ReceiptOf,
                _ => WorkEdgeKind::On,
            };
            at = self
                .from
                .get(&at)?
                .iter()
                .find(|edge| edge.relation_kind.as_deref() == Some(through.as_str()))?
                .to
                .clone();
        }
        None
    }

    /// Orders compact card facts with the manual order rows held at this pin.
    ///
    /// # Errors
    /// A malformed manual order row.
    pub fn board_order_from_facts(
        &self,
        facts: &[hylla_storage::WorkCardFacts],
    ) -> Result<BoardOrder, WorkError> {
        self.order_of(facts)
    }

    fn order_of<'a>(
        &self,
        facts: impl IntoIterator<Item = &'a hylla_storage::WorkCardFacts>,
    ) -> Result<BoardOrder, WorkError> {
        let mut lists: HashMap<String, (Vec<NodeId>, Snapshot)> = HashMap::new();
        for id in self.ids_of(WorkNodeKind::Order) {
            let read = self.version(&id)?;
            let order = read.node.order.unwrap_or_default();
            lists.insert(read.node.body, (order, read.window.version_start));
        }
        let mut members: BTreeMap<String, Vec<(NodeId, bool, Snapshot)>> = BTreeMap::new();
        let mut archived: Vec<(Snapshot, NodeId)> = Vec::new();
        for fact in facts {
            let Some(column) = fact.column.as_ref().or(fact.step_column.as_ref()) else {
                continue;
            };
            if fact.archived {
                archived.push((fact.current_start, fact.id.clone()));
                continue;
            }
            members.entry(column.clone()).or_default().push((
                fact.id.clone(),
                fact.pinned,
                fact.first_start.max(fact.thread_latest),
            ));
        }
        let latest_first = |a: &&(NodeId, bool, Snapshot), b: &&(NodeId, bool, Snapshot)| {
            b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0))
        };
        let mut columns = BTreeMap::new();
        for (column, cards) in members {
            let (list, placed_at) = lists
                .get(&column)
                .map_or((&[][..], None), |(list, at)| (list.as_slice(), Some(*at)));
            // A placed card keeps its place only until its next activity: the
            // write that placed it is its latest until something else lands.
            let listed: std::collections::HashSet<&NodeId> = list.iter().collect();
            let kept = |id: &NodeId, active: Snapshot| {
                listed.contains(id) && placed_at.is_some_and(|at| active <= at)
            };
            let mut pinned: Vec<&(NodeId, bool, Snapshot)> =
                cards.iter().filter(|(_, pin, _)| *pin).collect();
            pinned.sort_by(latest_first);
            let mut arrived: Vec<&(NodeId, bool, Snapshot)> = cards
                .iter()
                .filter(|(id, pin, active)| !*pin && !kept(id, *active))
                .collect();
            arrived.sort_by(latest_first);
            let by_id: HashMap<&NodeId, &(NodeId, bool, Snapshot)> =
                cards.iter().map(|card| (&card.0, card)).collect();
            let placed = list.iter().filter_map(|id| {
                by_id
                    .get(id)
                    .copied()
                    .filter(|(card, pin, active)| !*pin && kept(card, *active))
            });
            let order = pinned
                .into_iter()
                .chain(arrived)
                .chain(placed)
                .map(|(id, _, _)| id.clone())
                .collect();
            columns.insert(column, order);
        }
        archived.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        Ok(BoardOrder {
            columns,
            archived: archived.into_iter().map(|(_, id)| id).collect(),
        })
    }
}

/// The whole board at one write, with what ordering it needs beyond that
/// write: when each card was made. Cheap to clone; a clone shares its rows.
///
/// What every card's entry and place derive from is kept with it and moved
/// forward for the cards a write reached, so a reader pays for those cards
/// and not for the whole board.
#[derive(Clone)]
pub struct BoardHead {
    /// Every node and edge open at the write.
    pub head: WorkHead,
    /// The first version of every card made at or before the write, closed
    /// or open, by id, as [`WorkGraph::first_versions`] reads it.
    pub created: Arc<BTreeMap<NodeId, WorkNodeVersion>>,
    /// Every open card, in id order, with [`WorkHead::card_touched`].
    touched: Arc<BTreeMap<NodeId, Snapshot>>,
    /// What ordering needs of every card on a column.
    facts: Arc<BTreeMap<NodeId, hylla_storage::WorkCardFacts>>,
    /// [`WorkHead::board_order`] at the write.
    order: Arc<BoardOrder>,
}

impl BoardHead {
    fn build(
        head: WorkHead,
        created: BTreeMap<NodeId, WorkNodeVersion>,
    ) -> Result<Self, WorkError> {
        let mut board = Self {
            head,
            created: Arc::new(created),
            touched: Arc::default(),
            facts: Arc::default(),
            order: Arc::default(),
        };
        let cards = board.head.ids_of(WorkNodeKind::Card);
        board.restate(cards)?;
        Ok(board)
    }

    /// Every open card with what it last touched, in id order: the cards
    /// [`WorkHead::ids_of`] lists, with [`WorkHead::card_touched`] of each.
    #[must_use]
    pub fn touched(&self) -> &Arc<BTreeMap<NodeId, Snapshot>> {
        &self.touched
    }

    /// "Your order" at the write, as [`WorkHead::board_order`] gives it.
    #[must_use]
    pub fn order(&self) -> &Arc<BoardOrder> {
        &self.order
    }

    /// Restates `cards` from the view as it is now, then orders the board.
    fn restate(&mut self, cards: impl IntoIterator<Item = NodeId>) -> Result<(), WorkError> {
        let touched = Arc::make_mut(&mut self.touched);
        let facts = Arc::make_mut(&mut self.facts);
        for card in cards {
            let open = self
                .head
                .rows
                .get(&card)
                .is_some_and(|row| row.core.kind.as_str() == WorkNodeKind::Card.as_str());
            if !open {
                touched.remove(&card);
                facts.remove(&card);
                continue;
            }
            touched.insert(card.clone(), self.head.card_touched(&card)?);
            match self.head.card_fact(&card, &self.created)? {
                Some(fact) => facts.insert(card, fact),
                None => facts.remove(&card),
            };
        }
        self.order = Arc::new(self.head.order_of(self.facts.values())?);
        Ok(())
    }

    /// Moves the board forward to `at`. A card first seen in rows opened
    /// since takes the earliest of them as its first version, even one a
    /// later write in the same stretch closed. Every card a changed row or
    /// edge sits on, before the move or after it, is restated.
    async fn refresh(&mut self, work: &WorkGraph, at: Snapshot) -> Result<(), WorkError> {
        let mut first: BTreeMap<NodeId, Node> = BTreeMap::new();
        let mut changed = std::collections::HashSet::new();
        let mut reached = BTreeSet::new();
        let created = &self.created;
        self.head
            .refresh_seeing(work, at, |before, delta| {
                for row in &delta.opened_nodes {
                    if row.core.kind.as_str() == WorkNodeKind::Card.as_str()
                        && !created.contains_key(&row.core.id)
                        && !first.contains_key(&row.core.id)
                    {
                        // Opened rows come earliest first.
                        first.insert(row.core.id.clone(), row.clone());
                    }
                }
                changed = delta.touched_ids();
                reached.extend(changed.iter().filter_map(|id| before.shown_on(id)));
            })
            .await?;
        if !first.is_empty() {
            let mut made = Vec::with_capacity(first.len());
            for (id, row) in first {
                made.push((
                    id,
                    WorkNodeVersion {
                        node: decode(&row)?,
                        window: row.version,
                    },
                ));
            }
            Arc::make_mut(&mut self.created).extend(made);
        }
        reached.extend(changed.iter().filter_map(|id| self.head.shown_on(id)));
        self.restate(reached)
    }
}

/// One card's own row at a pin, for a check made before reading anything else.
#[derive(Debug, Clone)]
pub struct CardAt {
    /// The row.
    pub node: WorkNode,
    /// Its key.
    pub key: String,
    /// The column it sits in: its own, or for a run's card the one its body holds.
    pub column: Option<String>,
}

/// "Your order" across the board.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardOrder {
    /// Every column holding a card, by column, its cards top first.
    pub columns: BTreeMap<String, Vec<NodeId>>,
    /// Archived cards, the most recently archived first.
    pub archived: Vec<NodeId>,
}

impl BoardOrder {
    /// Where card `id` sits in `column`, counted from the top.
    #[must_use]
    pub fn position(&self, column: &str, id: &NodeId) -> Option<usize> {
        self.columns
            .get(column)
            .and_then(|cards| cards.iter().position(|c| c == id))
    }
}

/// The sources of `edges`, earliest written first. Keys are minted at random,
/// so id order is a shuffle. An edge is written with its source, and a new
/// version of the node it points at leaves it as it was. Id breaks a tie.
#[must_use]
pub fn added_order<'a>(edges: impl Iterator<Item = &'a Edge>) -> Vec<NodeId> {
    let mut from: Vec<&Edge> = edges.collect();
    from.sort_by(|a, b| {
        (a.version.version_start, a.from.as_str()).cmp(&(b.version.version_start, b.from.as_str()))
    });
    from.into_iter().map(|e| e.from.clone()).collect()
}

/// A bad row a facts read names is a row failure, whichever read met it.
fn facts_error(error: StorageError) -> WorkError {
    match error {
        StorageError::WorkNodeCorrupt { id, reason } => WorkError::Corrupt { id, reason },
        error => WorkError::Storage(error),
    }
}

impl WorkGraph {
    /// A file-change token comparable only on this graph's persistent reader.
    ///
    /// `None` means storage was supplied through the port or has no separate
    /// file reader. It is not evidence that the work graph stayed unchanged.
    ///
    /// # Errors
    /// Storage failure while sampling the file reader.
    pub async fn data_version(&self) -> Result<Option<i64>, WorkError> {
        match &self.file {
            Some(file) => Ok(file.data_version().await.map_err(StorageError::from)?),
            None => Ok(None),
        }
    }

    /// The latest write `work.db` records, closes included: it moves on every
    /// write through any handle or process, and on nothing else, so a reader
    /// holding the value it last read knows whether anything changed.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn high_water(&self) -> Result<Snapshot, WorkError> {
        Ok(self.storage.high_water(&self.scope).await?)
    }

    /// The ids of every `kind` node a write closed strictly after `since`, and
    /// at or before `upto`, each once, in id order. A node edited since is here
    /// as well as open at HEAD; one deleted is here and not open. Reads only
    /// the closed windows, never the whole history.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn closed_since(
        &self,
        kind: WorkNodeKind,
        since: Snapshot,
        upto: Snapshot,
    ) -> Result<Vec<NodeId>, WorkError> {
        let rows: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![kind.as_str().into()],
                snapshot: Some(SnapshotPredicate::ClosedAfter(since)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        let mut ids: Vec<NodeId> = rows
            .into_iter()
            .filter(|row| row.version.version_end.is_some_and(|end| end <= upto))
            .map(|row| row.core.id)
            .collect();
        ids.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        ids.dedup();
        Ok(ids)
    }

    /// Every node and edge open at the latest write, read at that write's
    /// snapshot, so a write landing during the read is not half seen: every
    /// write lands above the mark it read, never at or below it.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn head(&self) -> Result<WorkHead, WorkError> {
        self.head_at(self.high_water().await?).await
    }

    /// The whole board at the latest write, as [`head`](Self::head) reads it,
    /// with every card's first version. This graph holds the last one it
    /// built and moves it forward by reading only the rows written or closed
    /// since, so a reader checking the board often pays for what changed,
    /// never for the whole graph or every card's history again.
    ///
    /// # Errors
    /// Storage failure, or a malformed card row. A failure drops the held
    /// board, so the next call reads it whole again.
    pub async fn board_head(&self) -> Result<BoardHead, WorkError> {
        let mut held = self.board.lock().await;
        let result = self.board_head_held(&mut held).await;
        if result.is_err() {
            *held = None;
        }
        result
    }

    async fn board_head_held(&self, held: &mut Option<BoardHead>) -> Result<BoardHead, WorkError> {
        let at = self.high_water().await?;
        if let Some(board) = held.as_mut() {
            if at == board.head.at {
                return Ok(board.clone());
            }
            // A mark below the one held means `work.db` is not the file this
            // board was read from: it was put back from an older copy.
            if at > board.head.at && self.same_store(board).await? {
                board.refresh(self, at).await?;
                return Ok(board.clone());
            }
        }
        let head = self.head_at(at).await?;
        let created = self
            .first_versions(WorkNodeKind::Card)
            .await?
            .into_iter()
            .filter(|(_, first)| first.window.version_start <= at)
            .collect();
        let board = BoardHead::build(head, created)?;
        *held = Some(board.clone());
        Ok(board)
    }

    /// Whether the earliest card the held board knows still reads, at its
    /// first write, as the very version the board holds: each version is
    /// minted its own uuid, so another store never matches. A `work.db`
    /// swapped for another store under a running app fails it whatever its
    /// mark, and the board is read again whole. One row read.
    ///
    /// Not covered: the same store put back from an older copy that has
    /// since been written past the held mark keeps that row, and the board
    /// then misses what the copy lost. Card
    /// board-view-swapped-work-db-2026-11-11.
    async fn same_store(&self, board: &BoardHead) -> Result<bool, WorkError> {
        let Some(first) = board.created.values().min_by_key(|first| {
            (
                first.window.version_start,
                first.node.id.as_str().to_owned(),
            )
        }) else {
            return Ok(true);
        };
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(
                &self.scope,
                std::slice::from_ref(&first.node.id),
                first.window.version_start,
            )
            .try_collect()
            .await?;
        match rows.first() {
            Some(row) => Ok(decode(row)?.uuid == first.node.uuid),
            None => Ok(false),
        }
    }

    /// Facts of the cards with these ids at the caller's pin, in id order; an id
    /// with no card there is left out.
    ///
    /// # Errors
    /// Invalid stored facts of one of them or storage failure.
    pub async fn card_facts_of_at(
        &self,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, WorkError> {
        self.selected_card_facts(WorkCardSelection::Ids(ids.to_vec()), at)
            .await
    }

    /// Facts of the cards whose key starts with `start`, at the caller's pin.
    ///
    /// # Errors
    /// Invalid stored facts of one of them or storage failure.
    pub async fn card_facts_starting_at(
        &self,
        start: &str,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, WorkError> {
        self.selected_card_facts(
            WorkCardSelection::IdsStarting(self.card_id_named(start).to_string()),
            at,
        )
        .await
    }

    /// Facts of the open cards these columns hold at the caller's pin: every card a
    /// column's order is made of, and no archived one, which takes no place in it.
    ///
    /// # Errors
    /// Invalid stored facts of one of them or storage failure.
    pub async fn card_facts_in_columns_at(
        &self,
        columns: &[String],
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, WorkError> {
        self.selected_card_facts(WorkCardSelection::Columns(columns.to_vec()), at)
            .await
    }

    async fn selected_card_facts(
        &self,
        cards: WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardFacts>, WorkError> {
        self.storage
            .work_card_facts_of(&self.scope, &cards, at)
            .await
            .map_err(facts_error)
    }

    /// The id a card with the key `named` has, or the start of the ids of every card
    /// whose key starts with it. A name [`id_for`](Self::id_for) refuses, which no
    /// card can hold, is still a name to look for: it finds nothing.
    #[must_use]
    pub fn card_id_named(&self, named: &str) -> NodeId {
        NodeIdBuilder::new(&self.artifact)
            .segment(WorkNodeKind::Card.segment())
            .segment(named)
            .build()
    }

    /// Recipient removal history at the caller's pin without discussion bodies.
    ///
    /// # Errors
    /// Malformed removal content or storage failure.
    pub async fn recipient_removals_at(
        &self,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<Vec<String>>, WorkError> {
        self.storage
            .work_recipient_removals(&self.scope, card, at)
            .await
            .map_err(|error| match error {
                StorageError::WorkNodeCorrupt { id, reason } => WorkError::Corrupt { id, reason },
                error => WorkError::Storage(error),
            })
    }

    /// Orders already-read card facts at their shared pin without reading them again.
    ///
    /// # Errors
    /// Invalid order rows or storage failure.
    pub async fn board_order_from_facts_at(
        &self,
        facts: &[hylla_storage::WorkCardFacts],
        at: Snapshot,
    ) -> Result<BoardOrder, WorkError> {
        self.board_orders_head_at(at)
            .await?
            .board_order_from_facts(facts)
    }

    /// Only the manual order rows at a pin: what a move anchors each new list
    /// on, and with compact card facts all it needs to order the board.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_orders_head_at(&self, at: Snapshot) -> Result<WorkHead, WorkError> {
        let nodes: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![WorkNodeKind::Order.as_str().into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        Ok(self.orders_head(nodes, at))
    }

    /// The manual order rows of these columns alone, at a pin. A column name that
    /// makes no order key has no order row: the write that makes one refuses it.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn column_orders_head_at(
        &self,
        columns: &[String],
        at: Snapshot,
    ) -> Result<WorkHead, WorkError> {
        let ids: Vec<NodeId> = columns
            .iter()
            .filter_map(|column| {
                self.id_for(WorkNodeKind::Order, &crate::order_key(column))
                    .ok()
            })
            .collect();
        let nodes: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, &ids, at)
            .try_collect()
            .await?;
        Ok(self.orders_head(nodes, at))
    }

    /// "Your order" as far as `cards` need it, with `ahead` laid over it: the columns
    /// they sit in, the column a decision ahead sends a card to, and the cards it
    /// sends. No other column is read, so the answer names only these columns and
    /// says nothing of the rest.
    ///
    /// # Errors
    /// Invalid stored facts of a card read, a malformed order row, a card a decision
    /// names with no row at the pin, or storage failure.
    pub async fn board_order_around_at(
        &self,
        cards: &[hylla_storage::WorkCardFacts],
        ahead: &crate::settings_request::DecisionsAhead,
        at: Snapshot,
    ) -> Result<BoardOrder, WorkError> {
        let mut columns: BTreeSet<String> = cards
            .iter()
            .filter(|fact| !fact.archived)
            .filter_map(|fact| fact.column.as_ref().or(fact.step_column.as_ref()))
            .cloned()
            .collect();
        columns.extend(ahead.column.iter().cloned());
        let columns: Vec<String> = columns.into_iter().collect();
        let mut facts = self.card_facts_in_columns_at(&columns, at).await?;
        let moved: Vec<NodeId> = ahead.cards().into_iter().collect();
        facts.extend(self.card_facts_of_at(&moved, at).await?);
        // A card a decision sends can sit in a column read above.
        facts.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        facts.dedup_by(|a, b| a.id == b.id);
        let mut order = self
            .column_orders_head_at(&columns, at)
            .await?
            .board_order_from_facts(&facts)?;
        ahead.reorder_from_facts(&facts, &mut order)?;
        Ok(order)
    }

    fn orders_head(&self, nodes: Vec<Node>, at: Snapshot) -> WorkHead {
        let decoded = nodes
            .iter()
            .map(|row| (row.core.id.clone(), Arc::new(std::sync::OnceLock::new())))
            .collect();
        WorkHead {
            at,
            scope: self.scope.clone(),
            rows: Arc::new(
                nodes
                    .into_iter()
                    .map(|row| (row.core.id.clone(), Arc::new(row)))
                    .collect(),
            ),
            from: Arc::default(),
            into: Arc::default(),
            storage: Arc::clone(&self.storage),
            question_words: HashMap::new(),
            decoded: Arc::new(decoded),
            delivery_candidates: None,
            decode_calls: Arc::new(std::sync::atomic::AtomicU64::new(0)),
        }
    }

    /// The cards under `card` at one pin, in the order they came under it. Only
    /// the edges are read, so a caller can check each child before its content.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn card_children_at(
        &self,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Vec<NodeId>, WorkError> {
        let edges: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                std::slice::from_ref(card),
                true,
                &[WorkEdgeKind::ChildOf.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        Ok(added_order(edges.iter()))
    }

    /// The one card row `id` names at a pin, and nothing that hangs off it: what
    /// an access check needs, read before any other row can fail the read.
    /// `None` when no card holds that id at the pin: the row is missing, or it
    /// is not a card.
    ///
    /// # Errors
    /// A malformed card row or storage failure.
    pub async fn card_at(&self, id: &NodeId, at: Snapshot) -> Result<Option<CardAt>, WorkError> {
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, std::slice::from_ref(id), at)
            .try_collect()
            .await?;
        let Some(row) = rows.into_iter().next() else {
            return Ok(None);
        };
        let node = decode(&row)?;
        if node.kind != WorkNodeKind::Card {
            return Ok(None);
        }
        let column = match &node.column {
            Some(column) => Some(column.clone()),
            None => self
                .edge_target_at(id, WorkEdgeKind::StepOf, at)
                .await?
                .map(|_| node.body.clone()),
        };
        Ok(Some(CardAt {
            key: row.core.name.to_string(),
            node,
            column,
        }))
    }

    /// The kind of each card `ids` names at a pin, from the card rows alone in one
    /// read: a kind filter learns what it needs without reading any thread.
    ///
    /// # Errors
    /// A named card with no row at the pin, a row that is not a card, a malformed
    /// card row, or storage failure.
    pub async fn card_kinds_at(
        &self,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<HashMap<NodeId, Option<String>>, WorkError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, ids, at)
            .try_collect()
            .await?;
        let mut kinds = HashMap::with_capacity(rows.len());
        for row in &rows {
            let node = decode(row)?;
            if node.kind != WorkNodeKind::Card {
                return Err(WorkError::Corrupt {
                    id: node.id,
                    reason: "a card's kind was asked of a row that is not a card".to_owned(),
                });
            }
            kinds.insert(node.id, node.card_kind);
        }
        if let Some(id) = ids.iter().find(|id| !kinds.contains_key(*id)) {
            return Err(WorkError::Corrupt {
                id: id.clone(),
                reason: "a card has no row at the pin its kind was read at".to_owned(),
            });
        }
        Ok(kinds)
    }

    /// The card a thread entry hangs on at a pin, from edges alone: by its `on`
    /// edge, or for an answer through its question's. `None` for an id with no
    /// such edge.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn entry_card_at(
        &self,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Option<NodeId>, WorkError> {
        if WorkNodeKind::of_id(id) != Some(WorkNodeKind::Answer) {
            return self.edge_target_at(id, WorkEdgeKind::On, at).await;
        }
        match self.edge_target_at(id, WorkEdgeKind::Answers, at).await? {
            Some(question) => self.edge_target_at(&question, WorkEdgeKind::On, at).await,
            None => Ok(None),
        }
    }

    /// The card whose column decides who sees node `id` at a pin, from edges
    /// alone: the card itself, the card an entry hangs on, or the card of what a
    /// file or receipt hangs on. `None` for a node on no card.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn holding_card_at(
        &self,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<Option<NodeId>, WorkError> {
        let through = match WorkNodeKind::of_id(id) {
            Some(WorkNodeKind::Card) => return Ok(Some(id.clone())),
            Some(WorkNodeKind::Attachment) => WorkEdgeKind::AttachedTo,
            Some(WorkNodeKind::Receipt) => WorkEdgeKind::ReceiptOf,
            _ => return self.entry_card_at(id, at).await,
        };
        let Some(on) = self.edge_target_at(id, through, at).await? else {
            return Ok(None);
        };
        if WorkNodeKind::of_id(&on) == Some(WorkNodeKind::Card) {
            return Ok(Some(on));
        }
        self.entry_card_at(&on, at).await
    }

    async fn edge_target_at(
        &self,
        from: &NodeId,
        kind: WorkEdgeKind,
        at: Snapshot,
    ) -> Result<Option<NodeId>, WorkError> {
        let edges: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                std::slice::from_ref(from),
                false,
                &[kind.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        Ok(edges.into_iter().next().map(|edge| edge.to))
    }

    /// One identity's version at a caller's pin, without reading its kind's history.
    ///
    /// # Errors
    /// A missing or malformed row, or storage failure.
    pub async fn node_version_at(
        &self,
        id: &NodeId,
        at: Snapshot,
    ) -> Result<WorkNodeVersion, WorkError> {
        let row = self.storage.get_node_at(&self.scope, id, at).await?;
        Ok(WorkNodeVersion {
            node: decode(&row)?,
            window: row.version,
        })
    }

    /// The first version of the earliest card made at or before `at`, deleted
    /// or not: the earliest entry of [`first_versions`](Self::first_versions)
    /// for cards, ties by id, read as one row. A delete closes a row and never
    /// removes it, so what this names never changes once a card exists. `None`
    /// while no card was made.
    ///
    /// # Errors
    /// A malformed row or storage failure.
    pub async fn first_card_at(&self, at: Snapshot) -> Result<Option<WorkNodeVersion>, WorkError> {
        let Some(row) = self
            .storage
            .first_opened_node_at(&self.scope, WorkNodeKind::Card.as_str(), at)
            .await?
        else {
            return Ok(None);
        };
        Ok(Some(WorkNodeVersion {
            node: decode(&row)?,
            window: row.version,
        }))
    }

    /// Each identity's version at its own pin, in the order asked, in one read:
    /// what a reader naming many cards' first versions needs without their history.
    ///
    /// # Errors
    /// A missing or malformed row, or storage failure.
    pub async fn node_versions_at(
        &self,
        pairs: &[(NodeId, Snapshot)],
    ) -> Result<Vec<WorkNodeVersion>, WorkError> {
        if pairs.is_empty() {
            return Ok(Vec::new());
        }
        let rows = self.storage.get_node_pairs(&self.scope, pairs).await?;
        if rows.len() != pairs.len() {
            return Err(WorkError::Corrupt {
                id: pairs[0].0.clone(),
                reason: "version batch omitted requested pairs".into(),
            });
        }
        rows.into_iter()
            .map(|row| {
                let row = row?;
                Ok(WorkNodeVersion {
                    node: decode(&row)?,
                    window: row.version,
                })
            })
            .collect()
    }

    /// A card's own thread at one pin, without other cards' discussions.
    /// Linked rows carry ownership context but never expand another discussion.
    ///
    /// # Errors
    /// A missing thread row or storage failure.
    pub async fn card_thread_head_at(
        &self,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<WorkHead, WorkError> {
        self.cards_thread_head_at(std::slice::from_ref(card), at)
            .await
    }

    /// These cards' own threads at one pin, read together, without any other
    /// card's discussion: what a reader showing several changed cards needs.
    ///
    /// # Errors
    /// A missing thread row or storage failure.
    pub async fn cards_thread_head_at(
        &self,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<WorkHead, WorkError> {
        let threads: std::collections::HashSet<NodeId> = cards.iter().cloned().collect();
        self.support_head_at(cards.to_vec(), Some(&threads), at, None)
            .await
    }

    /// Only the run rows at a pin: what names each run a board card is a step of.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn runs_head_at(&self, at: Snapshot) -> Result<WorkHead, WorkError> {
        let nodes: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                kinds: vec![WorkNodeKind::Run.as_str().into()],
                snapshot: Some(SnapshotPredicate::At(at)),
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        Ok(self.orders_head(nodes, at))
    }

    /// Each card's [`WorkHead::card_touched`] at the facts' pin, read from the
    /// thread's edges alone: no row of a thread is read, so a reader checking
    /// every card for change pays for the thread's shape, not its text.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn cards_touched_at(
        &self,
        facts: &[hylla_storage::WorkCardFacts],
        at: Snapshot,
    ) -> Result<BTreeMap<NodeId, Snapshot>, WorkError> {
        // The facts' activity already covers the card, its entries and their answers.
        let mut touched: BTreeMap<NodeId, Snapshot> = facts
            .iter()
            .map(|fact| (fact.id.clone(), fact.thread_latest))
            .collect();
        let mut owner: HashMap<NodeId, NodeId> = facts
            .iter()
            .map(|fact| (fact.id.clone(), fact.id.clone()))
            .collect();
        let cards: Vec<NodeId> = touched.keys().cloned().collect();
        let mut items = Vec::new();
        for edge in self.incoming_at(&cards, &[WorkEdgeKind::On], at).await? {
            owner.entry(edge.from.clone()).or_insert(edge.to);
            items.push(edge.from);
        }
        let mut answers = Vec::new();
        for edge in self
            .incoming_at(&items, &[WorkEdgeKind::Answers], at)
            .await?
        {
            if let Some(card) = owner.get(&edge.to).cloned() {
                owner.entry(edge.from.clone()).or_insert(card);
                answers.push(edge.from);
            }
        }
        let hung_on: Vec<NodeId> = cards.into_iter().chain(items).chain(answers).collect();
        // A file or a receipt is never revised: each is written once with its
        // edge, so the edge opens when the row does. An edge reopened by a write
        // to what it hangs on opens at that write, which the facts already count.
        for edge in self
            .incoming_at(
                &hung_on,
                &[WorkEdgeKind::AttachedTo, WorkEdgeKind::ReceiptOf],
                at,
            )
            .await?
        {
            if let Some(card) = owner.get(&edge.to)
                && let Some(latest) = touched.get_mut(card)
            {
                *latest = (*latest).max(edge.version.version_start);
            }
        }
        Ok(touched)
    }

    async fn incoming_at(
        &self,
        to: &[NodeId],
        kinds: &[WorkEdgeKind],
        at: Snapshot,
    ) -> Result<Vec<Edge>, WorkError> {
        let kinds: Vec<String> = kinds.iter().map(|kind| kind.as_str().to_owned()).collect();
        Ok(self
            .storage
            .edges_by_ids_at(&self.scope, to, true, &kinds, at)
            .try_collect()
            .await?)
    }

    /// Who has written on `card` at one pin: the card, the entries on it and the
    /// answers to them, and nothing hanging off those. A bad receipt, file or link
    /// target says nothing of who wrote, so it cannot fail a read of this. `None` when
    /// no row holds `card` at the pin. An edge from a node with no open row stays in
    /// the view, so whoever reads that node fails loud.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn card_writers_head_at(
        &self,
        card: &NodeId,
        at: Snapshot,
    ) -> Result<Option<WorkHead>, WorkError> {
        let mut rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, std::slice::from_ref(card), at)
            .try_collect()
            .await?;
        if rows.is_empty() {
            return Ok(None);
        }
        let entries: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                std::slice::from_ref(card),
                true,
                &[WorkEdgeKind::On.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        let mut ids: Vec<NodeId> = entries.iter().map(|edge| edge.from.clone()).collect();
        let answers: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                &ids,
                true,
                &[WorkEdgeKind::Answers.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        ids.extend(answers.iter().map(|edge| edge.from.clone()));
        let written: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, &ids, at)
            .try_collect()
            .await?;
        rows.extend(written);
        Ok(Some(self.view_of(
            rows.into_iter(),
            entries.into_iter().chain(answers),
            at,
        )))
    }

    /// Only addressed entries and their rendering context belong in a channel read.
    ///
    /// # Errors
    /// Invalid stored context or storage failure.
    pub async fn recipient_head_at(
        &self,
        recipients: &[String],
        at: Snapshot,
    ) -> Result<WorkHead, WorkError> {
        self.recipient_head_timed_at(recipients, at)
            .await
            .map(|(head, _, _)| head)
    }

    /// Candidate identities retain their pin while validated Received items are excluded.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn recipient_ids_at(
        &self,
        recipients: &[String],
        at: Snapshot,
    ) -> Result<Vec<NodeId>, WorkError> {
        self.recipient_ids_timed_at(recipients, at)
            .await
            .map(|(ids, _, _, _, _, _)| ids)
    }

    /// Separates routing scans from validated receipt filtering for diagnostics.
    ///
    /// # Errors
    /// Missing or malformed receipt context or storage failure.
    pub async fn recipient_ids_timed_at(
        &self,
        recipients: &[String],
        at: Snapshot,
    ) -> Result<
        (
            Vec<NodeId>,
            std::time::Duration,
            std::time::Duration,
            std::time::Duration,
            [std::time::Duration; 3],
            [usize; 2],
        ),
        WorkError,
    > {
        self.recipient_ids_with_receipts_at(recipients, at, None)
            .await
    }

    async fn recipient_ids_with_receipts_at(
        &self,
        recipients: &[String],
        at: Snapshot,
        receipt_rows: Option<&mut HashMap<NodeId, Node>>,
    ) -> Result<
        (
            Vec<NodeId>,
            std::time::Duration,
            std::time::Duration,
            std::time::Duration,
            [std::time::Duration; 3],
            [usize; 2],
        ),
        WorkError,
    > {
        match self.refresh_receipt_projection().await {
            Ok(_)
            | Err(WorkError::Corrupt { .. })
            | Err(WorkError::Storage(StorageError::WorkReceiptProjectionUnsupported)) => {}
            Err(error) => return Err(error),
        }
        match self.refresh_addressed_projection().await {
            Ok(_)
            | Err(WorkError::Corrupt { .. })
            | Err(WorkError::Storage(StorageError::WorkReceiptProjectionUnsupported)) => {}
            Err(error) => return Err(error),
        }
        let started = std::time::Instant::now();
        let ids: Vec<NodeId> = self
            .storage
            .work_addressed_ids(self.scope.clone(), at, recipients.to_vec())
            .try_collect()
            .await?;
        let addressed = started.elapsed();
        let started = std::time::Instant::now();
        let rows: Vec<Node> = self
            .storage
            .work_validation_nodes_at(&self.scope, &ids, at)
            .try_collect()
            .await?;
        let rows: HashMap<_, _> = rows
            .into_iter()
            .map(|row| (row.core.id.clone(), row))
            .collect();
        let mut candidates = Vec::new();
        let mut provenance_ids = std::collections::HashSet::new();
        for id in ids {
            let row = rows.get(&id).ok_or_else(|| StorageError::NodeNotFound {
                scope: self.scope.clone(),
                id: id.clone(),
            })?;
            let item = decode(row)?;
            let provenance = matches!(item.change, Some(super::BoardChange::Recipients { ref added, .. }) if added.iter().any(|name| recipients.contains(name)));
            if provenance {
                provenance_ids.insert(id.clone());
            }
            if !recipients.iter().any(|name| name == item.author.as_str()) || provenance {
                candidates.push(id);
            }
        }
        let validation = started.elapsed();
        let started = std::time::Instant::now();
        let (ids, stages, counts) = self
            .without_received(candidates, recipients, at, &provenance_ids, receipt_rows)
            .await?;
        Ok((
            ids,
            addressed,
            validation,
            started.elapsed(),
            stages,
            counts,
        ))
    }

    async fn without_received(
        &self,
        ids: Vec<NodeId>,
        recipients: &[String],
        at: Snapshot,
        provenance_ids: &std::collections::HashSet<NodeId>,
        receipt_rows: Option<&mut HashMap<NodeId, Node>>,
    ) -> Result<(Vec<NodeId>, [std::time::Duration; 3], [usize; 2]), WorkError> {
        let started = std::time::Instant::now();
        let edges: Vec<Edge> = self
            .storage
            .work_receipt_edges_at(&self.scope, &ids, recipients, at)
            .try_collect()
            .await?;
        let edge_time = started.elapsed();
        let started = std::time::Instant::now();
        let receipt_ids: Vec<_> = edges.iter().map(|edge| edge.from.clone()).collect();
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, &receipt_ids, at)
            .try_collect()
            .await?;
        let counts = [edges.len(), rows.len()];
        let node_time = started.elapsed();
        let started = std::time::Instant::now();
        let receipts: HashMap<_, _> = rows
            .iter()
            .map(|row| Ok((row.core.id.clone(), decode(row)?)))
            .collect::<Result<_, WorkError>>()?;
        if let Some(receipt_rows) = receipt_rows {
            receipt_rows.extend(rows.into_iter().map(|row| (row.core.id.clone(), row)));
        }
        let mut received = std::collections::HashSet::new();
        for edge in edges {
            let node = receipts
                .get(&edge.from)
                .ok_or_else(|| StorageError::NodeNotFound {
                    scope: self.scope.clone(),
                    id: edge.from.clone(),
                })?;
            let receipt = receipt_from(&edge.to, node.clone())?;
            if receipt.stage == super::ReceiptStage::Received && recipients.contains(&receipt.to) {
                received.insert(edge.to);
            }
        }
        // Recipient-add metadata was validated at this same pin before receipt filtering.
        received.retain(|id| !provenance_ids.contains(id));
        Ok((
            ids.into_iter()
                .filter(|id| !received.contains(id))
                .collect(),
            [edge_time, node_time, started.elapsed()],
            counts,
        ))
    }

    /// Only the selected candidates and their rendering support are hydrated.
    ///
    /// # Errors
    /// Missing required context or storage failure.
    pub async fn recipient_items_head_at(
        &self,
        ids: Vec<NodeId>,
        at: Snapshot,
    ) -> Result<WorkHead, WorkError> {
        self.support_head_at(ids, None, at, None).await
    }

    /// Separates recipient selection from context hydration for read diagnostics.
    ///
    /// # Errors
    /// Invalid stored context or storage failure.
    pub async fn recipient_head_timed_at(
        &self,
        recipients: &[String],
        at: Snapshot,
    ) -> Result<(WorkHead, std::time::Duration, std::time::Duration), WorkError> {
        self.recipient_head_cached_at(recipients, at, None).await
    }

    /// Reuses immutable decoded context while retaining one pinned recipient view.
    ///
    /// # Errors
    /// Invalid stored context or storage failure.
    pub async fn recipient_head_cached_at(
        &self,
        recipients: &[String],
        at: Snapshot,
        previous: Option<&WorkHead>,
    ) -> Result<(WorkHead, std::time::Duration, std::time::Duration), WorkError> {
        let started = std::time::Instant::now();
        let mut receipt_rows = HashMap::new();
        let (ids, _, _, _, _, _) = self
            .recipient_ids_with_receipts_at(recipients, at, Some(&mut receipt_rows))
            .await?;
        let projection = started.elapsed();
        let started = std::time::Instant::now();
        let head = self
            .support_head_with_receipts_at(ids, None, at, previous, receipt_rows)
            .await?;
        Ok((head, projection, started.elapsed()))
    }

    async fn support_head_at(
        &self,
        pending: Vec<NodeId>,
        threads: Option<&std::collections::HashSet<NodeId>>,
        at: Snapshot,
        previous: Option<&WorkHead>,
    ) -> Result<WorkHead, WorkError> {
        self.support_head_with_receipts_at(pending, threads, at, previous, HashMap::new())
            .await
    }

    async fn support_head_with_receipts_at(
        &self,
        mut pending: Vec<NodeId>,
        threads: Option<&std::collections::HashSet<NodeId>>,
        at: Snapshot,
        previous: Option<&WorkHead>,
        mut receipt_rows: HashMap<NodeId, Node>,
    ) -> Result<WorkHead, WorkError> {
        let delivery_candidates: Option<std::collections::HashSet<NodeId>> =
            threads.is_none().then(|| pending.iter().cloned().collect());
        let in_thread = |id: &NodeId| threads.is_some_and(|threads| threads.contains(id));
        let mut rows = HashMap::new();
        let mut edges = Vec::new();
        let support_decodes = previous.map_or_else(
            || Arc::new(std::sync::atomic::AtomicU64::new(0)),
            |head| Arc::clone(&head.decode_calls),
        );
        let mut decoded: HashMap<NodeId, Arc<std::sync::OnceLock<WorkNode>>> = HashMap::new();
        while !pending.is_empty() {
            let frontier: std::collections::BTreeSet<_> = std::mem::take(&mut pending)
                .into_iter()
                .filter(|id| !rows.contains_key(id))
                .collect();
            let frontier: Vec<_> = frontier.into_iter().collect();
            let mut fetched = HashMap::new();
            let mut missing = Vec::new();
            for id in &frontier {
                if let Some(row) = receipt_rows.remove(id) {
                    fetched.insert(id.clone(), row);
                } else {
                    missing.push(id.clone());
                }
            }
            let stored: Vec<Node> = self
                .storage
                .nodes_by_ids_at(&self.scope, &missing, at)
                .try_collect()
                .await?;
            fetched.extend(stored.into_iter().map(|row| (row.core.id.clone(), row)));
            let mut incoming_edges = HashMap::<NodeId, Vec<Edge>>::new();
            for (group, kinds) in [
                (
                    frontier
                        .iter()
                        .filter(|id| in_thread(id))
                        .cloned()
                        .collect::<Vec<_>>(),
                    vec!["on".into(), "attached_to".into(), "receipt_of".into()],
                ),
                (
                    frontier
                        .iter()
                        .filter(|id| {
                            threads.is_some()
                                && !in_thread(id)
                                && WorkNodeKind::of_id(id) == Some(WorkNodeKind::Question)
                        })
                        .cloned()
                        .collect(),
                    vec!["answers".into(), "attached_to".into(), "receipt_of".into()],
                ),
                (
                    frontier
                        .iter()
                        .filter(|id| {
                            !in_thread(id)
                                && !(threads.is_some()
                                    && WorkNodeKind::of_id(id) == Some(WorkNodeKind::Question))
                        })
                        .cloned()
                        .collect(),
                    vec!["attached_to".into(), "receipt_of".into()],
                ),
            ] {
                let found: Vec<Edge> = self
                    .storage
                    .edges_by_ids_at(&self.scope, &group, true, &kinds, at)
                    .try_collect()
                    .await?;
                for edge in found {
                    incoming_edges
                        .entry(edge.to.clone())
                        .or_default()
                        .push(edge);
                }
            }
            for id in frontier {
                let row = fetched
                    .remove(&id)
                    .ok_or_else(|| StorageError::NodeNotFound {
                        scope: self.scope.clone(),
                        id: id.clone(),
                    })?;
                let attached = incoming_edges.remove(&id).unwrap_or_default();
                pending.extend(attached.iter().map(|edge| edge.from.clone()));
                edges.extend(attached);
                rows.insert(id, Arc::new(row));
            }
        }
        let rendered: std::collections::HashSet<NodeId> = rows.keys().cloned().collect();
        let mut support: Vec<NodeId> = rendered.iter().cloned().collect();
        let mut expanded = std::collections::HashSet::new();
        while !support.is_empty() {
            let frontier: std::collections::BTreeSet<_> = std::mem::take(&mut support)
                .into_iter()
                .filter(|id| expanded.insert(id.clone()))
                .collect();
            let missing: Vec<_> = frontier
                .iter()
                .filter(|id| !rows.contains_key(*id))
                .cloned()
                .collect();
            let fetched: Vec<Node> = self
                .storage
                .nodes_by_ids_at(&self.scope, &missing, at)
                .try_collect()
                .await?;
            rows.extend(
                fetched
                    .into_iter()
                    .map(|row| (row.core.id.clone(), Arc::new(row))),
            );
            let frontier: Vec<_> = frontier
                .into_iter()
                .filter(|id| rows.contains_key(id))
                .collect();
            let outgoing: Vec<Edge> = self
                .storage
                .edges_by_ids_at(&self.scope, &frontier, false, &[], at)
                .try_collect()
                .await?;
            let mut outgoing_by_id = HashMap::<NodeId, Vec<Edge>>::new();
            for edge in outgoing {
                outgoing_by_id
                    .entry(edge.from.clone())
                    .or_default()
                    .push(edge);
            }
            // A whole-card reveal suppresses the original card even after receipt filtering
            // or pagination excludes the reveal from the delivery candidates. Only a candidate
            // card can be suppressed, so context cards skip this read: it stays cheap, and a
            // damaged line on an ancestor or link cannot fail the reader's view.
            let cards: Vec<_> = frontier
                .iter()
                .filter(|id| {
                    WorkNodeKind::of_id(id) == Some(WorkNodeKind::Card)
                        && delivery_candidates
                            .as_ref()
                            .is_some_and(|ids| ids.contains(*id))
                })
                .cloned()
                .collect();
            let incoming: Vec<Edge> = self
                .storage
                .edges_by_ids_at(&self.scope, &cards, true, &["on".into()], at)
                .try_collect()
                .await?;
            let line_ids: Vec<_> = incoming
                .iter()
                .filter(|edge| WorkNodeKind::of_id(&edge.from) == Some(WorkNodeKind::Comment))
                .map(|edge| edge.from.clone())
                .collect();
            let metadata: Vec<Node> = self
                .storage
                .work_validation_nodes_at(&self.scope, &line_ids, at)
                .try_collect()
                .await?;
            let mut reveals = std::collections::HashSet::new();
            for row in metadata {
                if matches!(
                    decode(&row)?.change,
                    Some(crate::BoardChange::Moved { revealed: true, .. })
                ) {
                    reveals.insert(row.core.id.clone());
                    support.push(row.core.id.clone());
                    // Validation rows omit display text; support traversal fetches full rows.
                }
            }
            edges.extend(
                incoming
                    .into_iter()
                    .filter(|edge| reveals.contains(&edge.from)),
            );
            let questions: Vec<_> = frontier
                .iter()
                .filter(|id| {
                    rendered.contains(*id)
                        && WorkNodeKind::of_id(id) == Some(WorkNodeKind::Question)
                })
                .cloned()
                .collect();
            let follow_ups: Vec<Edge> = self
                .storage
                .edges_by_ids_at(&self.scope, &questions, true, &["caused_by".into()], at)
                .try_collect()
                .await?;
            support.extend(follow_ups.iter().map(|edge| edge.from.clone()));
            edges.extend(follow_ups);
            for id in frontier {
                let slot = decoded.entry(id.clone()).or_insert_with(|| {
                    previous
                        .and_then(|head| {
                            head.rows
                                .get(&id)
                                .filter(|old| *old == &rows[&id])
                                .and_then(|_| head.decoded.get(&id))
                                .cloned()
                        })
                        .unwrap_or_else(|| Arc::new(std::sync::OnceLock::new()))
                });
                if slot.get().is_none() {
                    support_decodes.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                    let node = decode(&rows[&id])?;
                    let _ = slot.set(node);
                }
                let node = slot.get().expect("decoded support row");
                for link in node.links.iter().filter(|_| rendered.contains(&id)) {
                    match &link.target {
                        crate::LinkTarget::Card { id } => support.push(id.clone()),
                        crate::LinkTarget::Comment { id, card } => {
                            support.push(id.clone());
                            support.extend(card.iter().cloned());
                        }
                        crate::LinkTarget::File { attachment, .. } => {
                            support.push(attachment.clone())
                        }
                        crate::LinkTarget::Person { .. } => {}
                    }
                }
                if let Some(crate::BoardChange::Reparented { from, to }) = &node.change {
                    support.extend(from.iter().cloned());
                    support.extend(to.iter().cloned());
                }
                let outgoing = outgoing_by_id.remove(&id).unwrap_or_default();
                for edge in &outgoing {
                    if matches!(
                        edge.relation_kind.as_deref(),
                        Some(
                            "child_of" | "on" | "answers" | "attached_to" | "copy_of" | "caused_by"
                        )
                    ) {
                        support.push(edge.to.clone());
                    }
                }
                edges.extend(outgoing);
            }
        }
        edges.sort_by(|a, b| {
            (
                a.from.as_str(),
                a.to.as_str(),
                &a.relation_kind,
                a.version.version_start,
            )
                .cmp(&(
                    b.from.as_str(),
                    b.to.as_str(),
                    &b.relation_kind,
                    b.version.version_start,
                ))
        });
        edges.dedup_by(|a, b| a == b);
        let mut from: HashMap<NodeId, Vec<Arc<Edge>>> = HashMap::new();
        let mut into: HashMap<NodeId, Vec<Arc<Edge>>> = HashMap::new();
        for edge in edges {
            let edge = Arc::new(edge);
            into.entry(edge.to.clone())
                .or_default()
                .push(Arc::clone(&edge));
            from.entry(edge.from.clone()).or_default().push(edge);
        }
        Ok(WorkHead {
            at,
            scope: self.scope.clone(),
            rows: Arc::new(rows),
            from: Arc::new(from),
            into: Arc::new(into),
            decoded: Arc::new(decoded),
            decode_calls: support_decodes,
            delivery_candidates,
            storage: Arc::clone(&self.storage),
            question_words: HashMap::new(),
        })
    }

    /// A view at `at` holding only `rows`, the rows `ids` name, what those rows point
    /// at by edge, who answers them, and the card each named question stands on, for a
    /// rule that reads just these on a board it must not pay for. It is exactly the
    /// board at `at` for these rows only when the caller read `rows` at that mark.
    ///
    /// # Errors
    /// Storage failure.
    pub(crate) async fn narrow_head(
        &self,
        rows: Vec<Node>,
        ids: Vec<NodeId>,
        at: Snapshot,
    ) -> Result<WorkHead, WorkError> {
        let mut named: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, &ids, at)
            .try_collect()
            .await?;
        let found: Vec<NodeId> = named.iter().map(|row| row.core.id.clone()).collect();
        let mut outgoing: Vec<Edge> = self
            .storage
            .edges_by_ids_at(&self.scope, &found, false, &[], at)
            .try_collect()
            .await?;
        // A question is seen through its card, which no row need name, and a view
        // without that card would read a private question as public.
        let question_cards: Vec<NodeId> = outgoing
            .iter()
            .filter(|edge| {
                WorkNodeKind::of_id(&edge.from) == Some(WorkNodeKind::Question)
                    && edge.relation_kind.as_deref() == Some(WorkEdgeKind::On.as_str())
                    && !found.contains(&edge.to)
            })
            .map(|edge| edge.to.clone())
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect();
        let cards: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, &question_cards, at)
            .try_collect()
            .await?;
        let card_edges: Vec<Edge> = self
            .storage
            .edges_by_ids_at(&self.scope, &question_cards, false, &[], at)
            .try_collect()
            .await?;
        named.extend(cards);
        outgoing.extend(card_edges);
        let answers: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                &found,
                true,
                &[WorkEdgeKind::Answers.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        Ok(self.view_of(
            rows.into_iter().chain(named),
            outgoing.into_iter().chain(answers),
            at,
        ))
    }

    /// A view at `at` holding only these rows and edges.
    fn view_of(
        &self,
        rows: impl Iterator<Item = Node>,
        edges: impl Iterator<Item = Edge>,
        at: Snapshot,
    ) -> WorkHead {
        let rows: HashMap<NodeId, Arc<Node>> = rows
            .map(|row| (row.core.id.clone(), Arc::new(row)))
            .collect();
        let decoded = rows
            .keys()
            .map(|id| (id.clone(), Arc::new(std::sync::OnceLock::new())))
            .collect();
        let mut from: HashMap<NodeId, Vec<Arc<Edge>>> = HashMap::new();
        let mut into: HashMap<NodeId, Vec<Arc<Edge>>> = HashMap::new();
        for edge in edges {
            let edge = Arc::new(edge);
            into.entry(edge.to.clone())
                .or_default()
                .push(Arc::clone(&edge));
            from.entry(edge.from.clone()).or_default().push(edge);
        }
        WorkHead {
            at,
            scope: self.scope.clone(),
            rows: Arc::new(rows),
            from: Arc::new(from),
            into: Arc::new(into),
            decoded: Arc::new(decoded),
            delivery_candidates: None,
            decode_calls: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            storage: Arc::clone(&self.storage),
            question_words: HashMap::new(),
        }
    }

    /// Every work row at an already captured write mark.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn head_at(&self, at: Snapshot) -> Result<WorkHead, WorkError> {
        let pinned = Some(SnapshotPredicate::At(at));
        let nodes: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                snapshot: pinned,
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        let edges: Vec<Edge> = self
            .storage
            .edges(EdgeQuery {
                scope: Some(self.scope.clone()),
                snapshot: pinned,
                ..EdgeQuery::default()
            })
            .try_collect()
            .await?;
        let mut from: HashMap<NodeId, Vec<Arc<Edge>>> = HashMap::new();
        let mut into: HashMap<NodeId, Vec<Arc<Edge>>> = HashMap::new();
        for edge in edges {
            let edge = Arc::new(edge);
            into.entry(edge.to.clone())
                .or_default()
                .push(Arc::clone(&edge));
            from.entry(edge.from.clone()).or_default().push(edge);
        }
        let decoded = nodes
            .iter()
            .map(|row| (row.core.id.clone(), Arc::new(std::sync::OnceLock::new())))
            .collect();
        let head = WorkHead {
            at,
            scope: self.scope.clone(),
            rows: Arc::new(
                nodes
                    .into_iter()
                    .map(|row| (row.core.id.clone(), Arc::new(row)))
                    .collect(),
            ),
            from: Arc::new(from),
            into: Arc::new(into),
            delivery_candidates: None,
            decode_calls: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            decoded: Arc::new(decoded),
            storage: Arc::clone(&self.storage),
            question_words: HashMap::new(),
        };
        Ok(head)
    }
}
