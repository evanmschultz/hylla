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
    WorkNodeVersion, decode, receipt_metadata_value,
};
use crate::Reader;

#[cfg(test)]
#[path = "head/receipt_tests.rs"]
mod receipt_tests;

impl WorkGraph {
    /// Captures only this card's header and current invalidation clocks.
    pub async fn board_header_capture(
        &self,
        card: &NodeId,
    ) -> Result<hylla_storage::WorkBoardHeaderCapture, WorkError> {
        Ok(self
            .storage
            .work_board_header_capture(&self.scope, card)
            .await?)
    }
}

/// Refuses a card row whose stored `key` is not the key its `id` was made from. The id
/// decides which card a row is. A name saying another key, printed, would send the
/// reader's next write by it to that other card.
///
/// # Errors
/// [`WorkError::Corrupt`] naming `id`, a row failure.
pub fn check_stored_card_key(id: &NodeId, key: &str) -> Result<(), WorkError> {
    if id.as_str().rsplit_once('/').map(|(_, own)| own) == Some(key) {
        return Ok(());
    }
    Err(WorkError::Corrupt {
        id: id.clone(),
        reason: "the stored card key is not the key its id was made from".to_owned(),
    })
}

type QuestionWordResult = Result<(Option<String>, String), Arc<WorkError>>;

/// Item lookups share the capture's order without converting unrelated receipts.
#[derive(Clone)]
struct CapturedReceipts {
    rows: Vec<hylla_storage::WorkReceiptMetadata>,
    by_item: HashMap<NodeId, Vec<usize>>,
}

impl From<hylla_storage::WorkCurrentMetadata> for CapturedReceipts {
    fn from(metadata: hylla_storage::WorkCurrentMetadata) -> Self {
        let mut by_item: HashMap<NodeId, Vec<usize>> = HashMap::new();
        for (index, row) in metadata.receipts.iter().enumerate() {
            by_item.entry(row.item.clone()).or_default().push(index);
        }
        Self {
            rows: metadata.receipts,
            by_item,
        }
    }
}

fn capture_receipts(
    metadata: Result<Option<hylla_storage::WorkCurrentMetadata>, Arc<WorkError>>,
) -> Result<Option<Arc<CapturedReceipts>>, Arc<WorkError>> {
    metadata.map(|metadata| metadata.map(|metadata| Arc::new(metadata.into())))
}

/// Every work node and edge open at one snapshot.
///
/// Rows are decoded when asked for, so a malformed row fails only the reader
/// that reaches it, as it would on a read of that node alone.
#[derive(Clone)]
pub struct WorkHead {
    diagnostics: Option<Arc<hylla_storage_sqlite::read_diagnostics::ReadDiagnostics>>,
    at: Snapshot,
    metadata: Result<Option<Arc<CapturedReceipts>>, Arc<WorkError>>,
    scope: Scope,
    rows: HashMap<NodeId, Arc<Node>>,
    from: HashMap<NodeId, Vec<Arc<Edge>>>,
    into: HashMap<NodeId, Vec<Arc<Edge>>>,
    decode_calls: Arc<std::sync::atomic::AtomicU64>,
    decoded: HashMap<NodeId, Arc<std::sync::OnceLock<WorkNode>>>,
    storage: Arc<dyn hylla_storage::Storage>,
    question_words: HashMap<(NodeId, NodeId), QuestionWordResult>,
    delivery_candidates: Option<std::collections::HashSet<NodeId>>,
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
        let since = self.at;
        if self.delivery_candidates.is_some() {
            return Err(WorkError::RecipientViewRefreshUnsupported);
        }
        if at <= since {
            self.metadata = work
                .metadata_at_current_pin(since, self.rows.keys().cloned().collect(), &[])
                .await
                .map_err(Arc::new);
            return Ok(0);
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
        // Complete every fallible read before changing the retained view.
        let items = self
            .rows
            .keys()
            .cloned()
            .chain(opened_nodes.iter().map(|row| row.core.id.clone()))
            .collect();
        let metadata = work
            .metadata_at_current_pin(at, items, &[])
            .await
            .map_err(Arc::new);
        for row in closed_nodes
            .into_iter()
            .filter(|row| row.version.version_end.is_some_and(|end| end <= at))
        {
            if self
                .rows
                .get(&row.core.id)
                .is_some_and(|held| held.version.version_start == row.version.version_start)
            {
                self.rows.remove(&row.core.id);
                self.decoded.remove(&row.core.id);
            }
        }
        opened_nodes.sort_by_key(|row| row.version.version_start);
        for row in opened_nodes.into_iter().filter(|row| {
            !matches!(row.core.kind.as_str(), "work.receipt" | "work.notice")
                && row.version.version_start <= at
                && row.version.version_end.is_none_or(|end| end > at)
        }) {
            self.decoded
                .insert(row.core.id.clone(), Arc::new(std::sync::OnceLock::new()));
            self.rows.insert(row.core.id.clone(), Arc::new(row));
        }
        for edge in closed_edges
            .into_iter()
            .filter(|edge| edge.version.version_end.is_some_and(|end| end <= at))
        {
            let same = |held: &Edge| {
                held.from == edge.from
                    && held.to == edge.to
                    && held.edge_family == edge.edge_family
                    && held.relation_kind == edge.relation_kind
                    && held.algo_provenance == edge.algo_provenance
                    && held.span == edge.span
                    && held.version.version_start == edge.version.version_start
            };
            if let Some(edges) = self.from.get_mut(&edge.from) {
                edges.retain(|held| !same(held));
            }
            if let Some(edges) = self.into.get_mut(&edge.to) {
                edges.retain(|held| !same(held));
            }
        }
        for edge in opened_edges.into_iter().filter(|edge| {
            edge.relation_kind.as_deref() != Some("receipt_of")
                && edge.version.version_start <= at
                && edge.version.version_end.is_none_or(|end| end > at)
        }) {
            let edge = Arc::new(edge);
            self.into
                .entry(edge.to.clone())
                .or_default()
                .push(Arc::clone(&edge));
            self.from.entry(edge.from.clone()).or_default().push(edge);
        }
        self.question_words.clear();
        self.at = at;
        self.metadata = metadata;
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

    /// The key to print for card `id`: as stored, once its own id agrees.
    ///
    /// # Errors
    /// As [`key`](Self::key) and [`check_stored_card_key`].
    pub fn card_key(&self, id: &NodeId) -> Result<&str, WorkError> {
        let key = self.key(id)?;
        check_stored_card_key(id, key)?;
        Ok(key)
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

    /// The words an agent reads for a question on `card`: an automatic
    /// question shows the card's words as they are now, even once answered.
    ///
    /// Reads only stored nodes in this view, not prepared or caller-supplied
    /// words, so a view a person's route prepared never hands an agent
    /// answer-time words. Explicit questions keep their stored own words.
    ///
    /// # Errors
    /// A missing or malformed question, card or edge.
    pub fn card_question_words_now(
        &self,
        question: &WorkNode,
        card: &NodeId,
    ) -> Result<(Option<String>, String), WorkError> {
        if !self.is_automatic_question(&question.id, card)? {
            // The stored node, not the caller's copy, which a person's route
            // may have filled with answer-time words.
            let own = self.node_ref(&question.id)?;
            return Ok((own.title.clone(), own.body.clone()));
        }
        let current = self.node_ref(card)?;
        let (title, body) = super::card_question_text(current.title.as_deref(), &current.body)?;
        Ok((Some(title), body))
    }

    /// Whether `question` is the one `card` raised about itself: its single
    /// cause is the card it hangs on. Such a question stores the card's words
    /// as they were when it was asked, not words of its own.
    ///
    /// # Errors
    /// A question with more than one cause, or one caused by `card` but not
    /// on it.
    pub(crate) fn is_automatic_question(
        &self,
        question: &NodeId,
        card: &NodeId,
    ) -> Result<bool, WorkError> {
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
            return Ok(false);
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
        Ok(true)
    }

    fn question_word_source(
        &self,
        question: &NodeId,
        card: &NodeId,
    ) -> Result<QuestionWords, WorkError> {
        let node = self.node(question)?;
        if !self.is_automatic_question(question, card)? {
            return Ok(QuestionWords::Ready((node.title, node.body)));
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

    /// Captured receipts only: later metadata writes cannot change this view.
    ///
    /// # Errors
    /// [`WorkError::CurrentMetadataUnavailable`] without captured metadata, or
    /// [`WorkError::MetadataRead`] when its captured read failed.
    pub fn receipts(&self) -> Result<impl Iterator<Item = Receipt> + '_, WorkError> {
        if let Some(diagnostics) = &self.diagnostics {
            diagnostics.count(hylla_storage_sqlite::read_diagnostics::ReadEvent::ReceiptsCall);
        }
        let metadata = self.captured_receipts()?;
        let mut conversions = self.diagnostics.as_ref().and_then(|diagnostics| {
            diagnostics
                .counter(hylla_storage_sqlite::read_diagnostics::ReadEvent::ReceiptConversion)
        });
        Ok(metadata.rows.iter().map(move |row| {
            if let Some(counter) = &mut conversions {
                counter.count();
            }
            receipt_metadata_value(row)
        }))
    }

    /// The receipts on `item`, in the order they were written.
    ///
    /// # Errors
    /// As [`receipts`](Self::receipts).
    pub fn receipts_of(&self, item: &NodeId) -> Result<Vec<Receipt>, WorkError> {
        if let Some(diagnostics) = &self.diagnostics {
            diagnostics.count(hylla_storage_sqlite::read_diagnostics::ReadEvent::ReceiptsOfCall);
        }
        let metadata = self.captured_receipts()?;
        let mut conversions = self.diagnostics.as_ref().and_then(|diagnostics| {
            diagnostics
                .counter(hylla_storage_sqlite::read_diagnostics::ReadEvent::ReceiptConversion)
        });
        Ok(metadata
            .by_item
            .get(item)
            .into_iter()
            .flatten()
            .map(|&index| {
                if let Some(counter) = &mut conversions {
                    counter.count();
                }
                receipt_metadata_value(&metadata.rows[index])
            })
            .collect())
    }

    fn captured_receipts(&self) -> Result<&CapturedReceipts, WorkError> {
        self.metadata
            .as_ref()
            .map_err(|source| WorkError::MetadataRead {
                source: Arc::clone(source),
            })?
            .as_deref()
            .ok_or(WorkError::CurrentMetadataUnavailable { at: self.at })
    }

    /// Whether delivery state was captured while this graph pin was current.
    #[must_use]
    pub fn current_metadata_available(&self) -> bool {
        matches!(&self.metadata, Ok(Some(_)))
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
        let card = self.node(id)?;
        if card.column.is_some() {
            return Ok(card.column);
        }
        let step = self
            .edges_from(id)?
            .iter()
            .any(|e| e.kind == WorkEdgeKind::StepOf);
        Ok(step.then_some(card.body))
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
    /// the card or to an entry of its thread. A read receipt never counts: it
    /// records who read, and reading must not mark a card touched. A reader
    /// that holds what it saw at `s` has missed a change to this card exactly
    /// when this is after `s`.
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
    /// it: the entry itself, its files, and for a question each answer with its
    /// own files. Receipts do not count.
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

    /// `id`'s own version, and the files hung on it. A receipt is not a change
    /// to what it is on, so it never counts.
    fn own_touched(&self, id: &NodeId) -> Result<Snapshot, WorkError> {
        let mut latest = self.row(id)?.version.version_start;
        for source in self.sources_into(id, WorkEdgeKind::AttachedTo) {
            latest = latest.max(self.row(&source)?.version.version_start);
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
            let Some(column) = self.column_of(&id)? else {
                continue;
            };
            let read = self.version(&id)?;
            let first = if read.node.archived {
                read.window.version_start
            } else {
                created
                    .get(&id)
                    .ok_or_else(|| WorkError::Corrupt {
                        id: id.clone(),
                        reason: "card at HEAD has no first version".to_owned(),
                    })?
                    .window
                    .version_start
            };
            let active = if read.node.archived {
                first
            } else {
                self.active_at(&id, first)?
            };
            facts.push(hylla_storage::WorkCardFacts {
                key: self.key(&id)?.to_owned(),
                id,
                column: Some(column),
                step_column: None,
                archived: read.node.archived,
                pinned: read.node.pinned,
                current_start: read.window.version_start,
                first_start: first,
                thread_latest: active,
            });
        }
        self.board_order_from_facts(&facts)
    }

    /// Orders compact card facts with the manual order rows held at this pin.
    ///
    /// # Errors
    /// A malformed manual order row.
    pub fn board_order_from_facts(
        &self,
        facts: &[hylla_storage::WorkCardFacts],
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
            let kept = |id: &NodeId, active: Snapshot| {
                list.contains(id) && placed_at.is_some_and(|at| active <= at)
            };
            let mut pinned: Vec<&(NodeId, bool, Snapshot)> =
                cards.iter().filter(|(_, pin, _)| *pin).collect();
            pinned.sort_by(latest_first);
            let mut arrived: Vec<&(NodeId, bool, Snapshot)> = cards
                .iter()
                .filter(|(id, pin, active)| !*pin && !kept(id, *active))
                .collect();
            arrived.sort_by(latest_first);
            let placed = list.iter().filter_map(|id| {
                cards
                    .iter()
                    .find(|(card, pin, active)| card == id && !*pin && kept(card, *active))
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
    /// Current board headers changed after a metadata revision, without graph bodies.
    ///
    /// # Errors
    /// Storage failure or a revision outside this store's range.
    pub async fn board_header_feed(
        &self,
        after: Option<i64>,
    ) -> Result<hylla_storage::WorkBoardHeaderFeed, WorkError> {
        Ok(self
            .storage
            .work_board_header_feed(&self.scope, after)
            .await?)
    }

    /// Captures header changes and conditional current runs under one storage snapshot.
    ///
    /// # Errors
    /// Storage failure or an invalid metadata cursor.
    pub async fn board_header_feed_with_runs(
        &self,
        after: Option<i64>,
        runs_revision: Option<i64>,
    ) -> Result<hylla_storage::WorkBoardHeaderFeed, WorkError> {
        Ok(self
            .storage
            .work_board_header_feed_with_runs(&self.scope, after, runs_revision)
            .await?)
    }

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
        match self
            .storage
            .work_receipts_metadata_at_current_pin(&self.scope, None, None, &[])
            .await
        {
            Ok((at, metadata)) => self.head_at_with_metadata(at, Ok(metadata)).await,
            Err(error) => {
                // Graph reads remain useful; a delivery read still returns this failure.
                let at = self.high_water().await?;
                self.head_at_with_metadata(at, Err(Arc::new(WorkError::from(error))))
                    .await
            }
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

    /// Where every card with a key starting with `start` sits at the caller's pin, with
    /// nothing read of any card's thread.
    ///
    /// # Errors
    /// Invalid stored fields of one of them or storage failure.
    pub(crate) async fn card_places_starting_at(
        &self,
        start: &str,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, WorkError> {
        self.selected_card_places(
            WorkCardSelection::IdsStarting(self.card_id_named(start).to_string()),
            at,
        )
        .await
    }

    /// Where the cards with these ids sit at the caller's pin, in id order; an id with
    /// no card there is left out.
    ///
    /// # Errors
    /// Invalid stored fields of one of them or storage failure.
    pub(crate) async fn card_places_of_at(
        &self,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, WorkError> {
        self.selected_card_places(WorkCardSelection::Ids(ids.to_vec()), at)
            .await
    }

    async fn selected_card_places(
        &self,
        cards: WorkCardSelection,
        at: Snapshot,
    ) -> Result<Vec<hylla_storage::WorkCardPlace>, WorkError> {
        self.storage
            .work_card_places_of(&self.scope, &cards, at)
            .await
            .map_err(facts_error)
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
            metadata: Ok(None),
            scope: self.scope.clone(),
            rows: nodes
                .into_iter()
                .map(|row| (row.core.id.clone(), Arc::new(row)))
                .collect(),
            from: HashMap::new(),
            into: HashMap::new(),
            storage: Arc::clone(&self.storage),
            question_words: HashMap::new(),
            diagnostics: self.read_diagnostics(),
            decoded,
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

    /// These cards' threads at one pin, holding only what a board search reads
    /// of them: each card's row and its `step_of` edge, the entries `on` it,
    /// the answers to its questions and each question's causes, and the files
    /// on any of those. A search shows no receipt and follows no link, so
    /// neither is read, and every edge is read once, in the one direction the
    /// walk takes it. A row the search never reads, such as a malformed
    /// receipt, then fails it on neither read: the whole board read leaves
    /// such a row undecoded too. The full thread is
    /// [`cards_thread_head_at`](Self::cards_thread_head_at).
    ///
    /// # Errors
    /// Storage failure. An edge from a row with no open row here fails the
    /// reader that follows it, as on the whole board read.
    pub async fn cards_search_head_at(
        &self,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<WorkHead, WorkError> {
        let cards: Vec<NodeId> = cards
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut edges = self
            .edges_of_kinds_at(&cards, false, &[WorkEdgeKind::StepOf], at)
            .await?;
        let on_cards = self
            .edges_of_kinds_at(
                &cards,
                true,
                &[WorkEdgeKind::On, WorkEdgeKind::AttachedTo],
                at,
            )
            .await?;
        let sources = |edges: &[Edge], kind: WorkEdgeKind| -> BTreeSet<NodeId> {
            edges
                .iter()
                .filter(|edge| edge.relation_kind.as_deref() == Some(kind.as_str()))
                .map(|edge| edge.from.clone())
                .collect()
        };
        let entries = sources(on_cards.as_slice(), WorkEdgeKind::On);
        let (questions, others): (Vec<NodeId>, Vec<NodeId>) = entries
            .iter()
            .cloned()
            .partition(|id| WorkNodeKind::of_id(id) == Some(WorkNodeKind::Question));
        let on_questions = self
            .edges_of_kinds_at(
                &questions,
                true,
                &[WorkEdgeKind::Answers, WorkEdgeKind::AttachedTo],
                at,
            )
            .await?;
        // Only an agent's search asks whether a question is its card's own,
        // but the causes are a few edges and keep one read for every reader.
        let causes = self
            .edges_of_kinds_at(&questions, false, &[WorkEdgeKind::CausedBy], at)
            .await?;
        let on_others = self
            .edges_of_kinds_at(&others, true, &[WorkEdgeKind::AttachedTo], at)
            .await?;
        let answers: Vec<NodeId> = sources(on_questions.as_slice(), WorkEdgeKind::Answers)
            .into_iter()
            .collect();
        let on_answers = self
            .edges_of_kinds_at(&answers, true, &[WorkEdgeKind::AttachedTo], at)
            .await?;
        let mut ids: BTreeSet<NodeId> = cards.into_iter().collect();
        ids.extend(entries);
        ids.extend(answers);
        for hung in [&on_cards, &on_questions, &on_others, &on_answers] {
            ids.extend(sources(hung.as_slice(), WorkEdgeKind::AttachedTo));
        }
        let ids: Vec<NodeId> = ids.into_iter().collect();
        let rows: Vec<Node> = self
            .storage
            .nodes_by_ids_at(&self.scope, &ids, at)
            .try_collect()
            .await?;
        edges.extend(on_cards);
        edges.extend(on_questions);
        edges.extend(causes);
        edges.extend(on_others);
        edges.extend(on_answers);
        Ok(self.view_of(rows.into_iter(), edges.into_iter(), at))
    }

    async fn edges_of_kinds_at(
        &self,
        ids: &[NodeId],
        incoming: bool,
        kinds: &[WorkEdgeKind],
        at: Snapshot,
    ) -> Result<Vec<Edge>, WorkError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let kinds: Vec<String> = kinds.iter().map(|kind| kind.as_str().to_owned()).collect();
        Ok(self
            .storage
            .edges_by_ids_at(&self.scope, ids, incoming, &kinds, at)
            .try_collect()
            .await?)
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

    /// Each card's [`WorkHead::card_touched`] at the facts' pin, as numbers alone: no
    /// row or edge of a thread is mapped, so a reader checking every card for change
    /// pays one aggregate per card, not the board's edges.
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
        let cards: Vec<NodeId> = touched.keys().cloned().collect();
        // Files only: a receipt records who read, and reading never touches a
        // card. A file is never revised: it is written once with its edge, so
        // the edge opens when the row does. An edge reopened by a write to what
        // it hangs on opens at that write, which the facts already count. An
        // item `on` two cards would credit both; the write path never makes one.
        let hung = self
            .storage
            .work_cards_files_latest(&self.scope, &cards, at)
            .await?;
        for (card, newest) in hung {
            if let Some(newest) = newest
                && let Some(latest) = touched.get_mut(&card)
            {
                *latest = (*latest).max(newest);
            }
        }
        Ok(touched)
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
        let receipts = self
            .recipient_metadata_at_current_pin(at, ids.clone(), recipients)
            .await?
            .ok_or(WorkError::CurrentMetadataUnavailable { at })?;
        let edge_time = started.elapsed();
        let node_time = std::time::Duration::ZERO;
        let counts = [0, 0];
        let _unused_rows = receipt_rows;
        let started = std::time::Instant::now();
        let mut received: std::collections::HashSet<NodeId> = receipts
            .rows
            .iter()
            .filter(|row| {
                row.stage == super::ReceiptStage::Received && recipients.contains(&row.recipient)
            })
            .map(|row| row.item.clone())
            .collect();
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

    /// Captures current receipts only for the selected reader names and items.
    ///
    /// # Errors
    /// Missing required context, an old graph pin, or storage failure.
    pub async fn recipient_items_head_for_at(
        &self,
        ids: Vec<NodeId>,
        recipients: &[String],
        at: Snapshot,
    ) -> Result<WorkHead, WorkError> {
        if at != self.high_water().await? {
            return Err(WorkError::CurrentMetadataUnavailable { at });
        }
        let metadata = self
            .metadata_at_current_pin(at, ids.clone(), recipients)
            .await
            .map_err(Arc::new);
        let mut head = self.recipient_items_head_at(ids, at).await?;
        head.metadata = metadata;
        // A graph write during hydration must not pair old content with current receipts.
        if at != self.high_water().await? {
            return Err(WorkError::CurrentMetadataUnavailable { at });
        }
        Ok(head)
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
            .support_head_with_receipts_at(ids, None, at, previous, receipt_rows, recipients)
            .await?;
        if let Err(source) = &head.metadata
            && let WorkError::CurrentMetadataPinChanged { at, current } = source.as_ref()
        {
            return Err(WorkError::CurrentMetadataPinChanged {
                at: *at,
                current: *current,
            });
        }
        if !recipients.is_empty() {
            head.captured_receipts()?;
        }
        Ok((head, projection, started.elapsed()))
    }

    async fn support_head_at(
        &self,
        pending: Vec<NodeId>,
        threads: Option<&std::collections::HashSet<NodeId>>,
        at: Snapshot,
        previous: Option<&WorkHead>,
    ) -> Result<WorkHead, WorkError> {
        self.support_head_with_receipts_at(pending, threads, at, previous, HashMap::new(), &[])
            .await
    }

    async fn support_head_with_receipts_at(
        &self,
        mut pending: Vec<NodeId>,
        threads: Option<&std::collections::HashSet<NodeId>>,
        at: Snapshot,
        previous: Option<&WorkHead>,
        mut receipt_rows: HashMap<NodeId, Node>,
        recipients: &[String],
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
                    vec!["on".into(), "attached_to".into()],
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
                    vec!["answers".into(), "attached_to".into()],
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
                    vec!["attached_to".into()],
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
            // Reveal provenance suppresses the original card even when its line is not a
            // delivery candidate because of receipt filtering or pagination.
            let cards: Vec<_> = frontier
                .iter()
                .filter(|id| {
                    delivery_candidates
                        .as_ref()
                        .is_some_and(|ids| ids.contains(*id))
                        && WorkNodeKind::of_id(id) == Some(WorkNodeKind::Card)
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
            metadata: if delivery_candidates.is_some() && recipients.is_empty() {
                Ok(None)
            } else if recipients.is_empty() {
                self.metadata_at_current_pin(at, rows.keys().cloned().collect(), recipients)
                    .await
                    .map_err(Arc::new)
            } else {
                self.recipient_metadata_at_current_pin(
                    at,
                    rows.keys().cloned().collect(),
                    recipients,
                )
                .await
                .map_err(Arc::new)
            },
            scope: self.scope.clone(),
            rows,
            from,
            into,
            decoded,
            decode_calls: support_decodes,
            delivery_candidates,
            storage: Arc::clone(&self.storage),
            question_words: HashMap::new(),
            diagnostics: self.read_diagnostics(),
        })
    }

    async fn recipient_metadata_at_current_pin(
        &self,
        at: Snapshot,
        items: Vec<NodeId>,
        recipients: &[String],
    ) -> Result<Option<Arc<CapturedReceipts>>, WorkError> {
        let (current, metadata) = self
            .storage
            .work_receipts_metadata_at_current_pin(&self.scope, Some(at), Some(&items), recipients)
            .await?;
        if current != at {
            return Err(WorkError::CurrentMetadataPinChanged { at, current });
        }
        Ok(metadata.map(|metadata| Arc::new(metadata.into())))
    }

    async fn metadata_at_current_pin(
        &self,
        at: Snapshot,
        items: Vec<NodeId>,
        recipients: &[String],
    ) -> Result<Option<Arc<CapturedReceipts>>, WorkError> {
        Ok(self
            .storage
            .work_receipts_metadata_at_current_pin(&self.scope, Some(at), Some(&items), recipients)
            .await?
            .1
            .map(|metadata| Arc::new(metadata.into())))
    }

    /// Validates held identities without walking unchanged card discussions.
    /// # Errors
    /// Storage failure or an adapter without indexed membership support.
    pub async fn board_receipt_members_at(
        &self,
        cards: &[NodeId],
        held: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<(NodeId, NodeId)>, WorkError> {
        Ok(self
            .storage
            .work_board_receipt_members_at(&self.scope, cards, held, at)
            .await?)
    }

    /// Captures the board mark without reading delivery rows.
    /// # Errors
    /// Storage failure or missing current metadata; no separate-read fallback.
    pub async fn board_metadata_mark(&self) -> Result<(Snapshot, i64), WorkError> {
        let (at, metadata) = self
            .storage
            .work_receipts_metadata_at_current_pin(&self.scope, None, Some(&[]), &[])
            .await?;
        let metadata = metadata.ok_or(WorkError::CurrentMetadataUnavailable { at })?;
        Ok((at, metadata.revision))
    }

    /// Board item identities from thread edges alone, without discussion bodies.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_receipt_items_at(
        &self,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<NodeId>, WorkError> {
        Ok(self
            .board_receipt_items_by_card_at(cards, at)
            .await?
            .into_values()
            .flatten()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect())
    }

    /// Board item identities grouped by their thread edges, without node payloads.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn board_receipt_items_by_card_at(
        &self,
        cards: &[NodeId],
        at: Snapshot,
    ) -> Result<BTreeMap<NodeId, BTreeSet<NodeId>>, WorkError> {
        let mut by_card: BTreeMap<NodeId, BTreeSet<NodeId>> = cards
            .iter()
            .map(|card| (card.clone(), BTreeSet::from([card.clone()])))
            .collect();
        if cards.is_empty() {
            return Ok(by_card);
        }
        let entries: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                cards,
                true,
                &[WorkEdgeKind::On.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        let mut question_cards: BTreeMap<NodeId, BTreeSet<NodeId>> = BTreeMap::new();
        for edge in entries {
            if let Some(items) = by_card.get_mut(&edge.to) {
                items.insert(edge.from.clone());
                if WorkNodeKind::of_id(&edge.from) == Some(WorkNodeKind::Question) {
                    question_cards.entry(edge.from).or_default().insert(edge.to);
                }
            }
        }
        let questions: Vec<NodeId> = question_cards.keys().cloned().collect();
        let answers: Vec<Edge> = self
            .storage
            .edges_by_ids_at(
                &self.scope,
                &questions,
                true,
                &[WorkEdgeKind::Answers.as_str().to_owned()],
                at,
            )
            .try_collect()
            .await?;
        for edge in answers {
            if let Some(owners) = question_cards.get(&edge.to) {
                for card in owners {
                    if let Some(items) = by_card.get_mut(card) {
                        items.insert(edge.from.clone());
                    }
                }
            }
        }
        Ok(by_card)
    }

    /// Captures only selected receipt state and its revision together.
    /// # Errors
    /// Storage failure, or a graph pin that is no longer current.
    pub async fn receipt_metadata_at(
        &self,
        at: Snapshot,
        items: &[NodeId],
    ) -> Result<hylla_storage::WorkCurrentMetadata, WorkError> {
        self.storage
            .work_receipts_metadata_at_current_pin(&self.scope, Some(at), Some(items), &[])
            .await?
            .1
            .ok_or(WorkError::CurrentMetadataUnavailable { at })
    }

    /// The current metadata revision is independent of the graph snapshot.
    /// # Errors
    /// Storage failure.
    pub async fn metadata_revision(&self) -> Result<i64, WorkError> {
        Ok(self.storage.work_metadata_revision(&self.scope).await?)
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
            metadata: Ok(None),
            scope: self.scope.clone(),
            rows,
            from,
            into,
            decoded,
            delivery_candidates: None,
            decode_calls: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            storage: Arc::clone(&self.storage),
            question_words: HashMap::new(),
            diagnostics: self.read_diagnostics(),
        }
    }

    /// Every work row at an already captured write mark.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn head_at(&self, at: Snapshot) -> Result<WorkHead, WorkError> {
        let metadata = self
            .storage
            .work_receipts_metadata_at_current_pin(&self.scope, Some(at), None, &[])
            .await
            .map(|(_, metadata)| metadata)
            .map_err(|error| Arc::new(WorkError::from(error)));
        self.head_at_with_metadata(at, metadata).await
    }

    async fn head_at_with_metadata(
        &self,
        at: Snapshot,
        metadata: Result<Option<hylla_storage::WorkCurrentMetadata>, Arc<WorkError>>,
    ) -> Result<WorkHead, WorkError> {
        let pinned = Some(SnapshotPredicate::At(at));
        let nodes: Vec<Node> = self
            .storage
            .nodes(NodeQuery {
                scope: Some(self.scope.clone()),
                snapshot: pinned,
                ..NodeQuery::default()
            })
            .try_filter(|row| {
                futures::future::ready(!matches!(
                    row.core.kind.as_str(),
                    "work.receipt" | "work.notice"
                ))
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
            .try_filter(|edge| {
                futures::future::ready(edge.relation_kind.as_deref() != Some("receipt_of"))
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
            metadata: capture_receipts(metadata),
            scope: self.scope.clone(),
            rows: nodes
                .into_iter()
                .map(|row| (row.core.id.clone(), Arc::new(row)))
                .collect(),
            from,
            into,
            delivery_candidates: None,
            decode_calls: Arc::new(std::sync::atomic::AtomicU64::new(0)),
            decoded,
            storage: Arc::clone(&self.storage),
            question_words: HashMap::new(),
            diagnostics: self.read_diagnostics(),
        };
        Ok(head)
    }
}
