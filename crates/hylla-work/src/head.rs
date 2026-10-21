//! The whole work graph as it stood at one write, read in a few statements.
//!
//! A reader that walks the graph node by node pays one storage call per node
//! and per edge it follows, and a write landing between two of those calls
//! shows it half a change. [`WorkGraph::head`] reads every open row and edge at
//! one pinned snapshot instead, and the walk then runs in memory.

use std::collections::{BTreeMap, HashMap};

use futures::TryStreamExt;
use hylla_model::{Edge, EdgeQuery, Node, NodeId, NodeQuery, Scope, Snapshot, SnapshotPredicate};
use hylla_storage::StorageError;

use super::{
    Receipt, WorkEdge, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind, WorkNodeVersion,
    decode, receipt_from,
};

/// Every work node and edge open at one snapshot.
///
/// Rows are decoded when asked for, so a malformed row fails only the reader
/// that reaches it, as it would on a read of that node alone.
pub struct WorkHead {
    at: Snapshot,
    scope: Scope,
    rows: HashMap<NodeId, Node>,
    from: HashMap<NodeId, Vec<Edge>>,
    into: HashMap<NodeId, Vec<Edge>>,
}

impl WorkHead {
    /// The snapshot this view is pinned at: the latest write it includes.
    #[must_use]
    pub fn at(&self) -> Snapshot {
        self.at
    }

    fn row(&self, id: &NodeId) -> Result<&Node, WorkError> {
        self.rows.get(id).ok_or_else(|| {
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
        decode(self.row(id)?)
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

    /// The sources of `kind` edges into `to`, in the order they were added.
    #[must_use]
    pub fn sources_into(&self, to: &NodeId, kind: WorkEdgeKind) -> Vec<NodeId> {
        added_order(
            self.into
                .get(to)
                .map_or(&[][..], Vec::as_slice)
                .iter()
                .filter(|e| e.relation_kind.as_deref() == Some(kind.as_str())),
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
        let mut active = created.max(self.version(id)?.window.version_start);
        for from in self.sources_into(id, WorkEdgeKind::On) {
            active = active.max(self.version(&from)?.window.version_start);
            for answer in self.sources_into(&from, WorkEdgeKind::Answers) {
                active = active.max(self.version(&answer)?.window.version_start);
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
        let mut lists: HashMap<String, (Vec<NodeId>, Snapshot)> = HashMap::new();
        for id in self.ids_of(WorkNodeKind::Order) {
            let read = self.version(&id)?;
            let order = read.node.order.unwrap_or_default();
            lists.insert(read.node.body, (order, read.window.version_start));
        }
        let mut members: BTreeMap<String, Vec<(NodeId, bool, Snapshot)>> = BTreeMap::new();
        let mut archived: Vec<(Snapshot, NodeId)> = Vec::new();
        for id in self.ids_of(WorkNodeKind::Card) {
            let Some(column) = self.column_of(&id)? else {
                continue;
            };
            let read = self.version(&id)?;
            if read.node.archived {
                archived.push((read.window.version_start, id));
                continue;
            }
            let first = created.get(&id).ok_or_else(|| WorkError::Corrupt {
                id: id.clone(),
                reason: "card at HEAD has no first version".to_owned(),
            })?;
            let active = self.active_at(&id, first.window.version_start)?;
            members
                .entry(column)
                .or_default()
                .push((id, read.node.pinned, active));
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
        let at = self.high_water().await?;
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
        let mut from: HashMap<NodeId, Vec<Edge>> = HashMap::new();
        let mut into: HashMap<NodeId, Vec<Edge>> = HashMap::new();
        for edge in edges {
            into.entry(edge.to.clone()).or_default().push(edge.clone());
            from.entry(edge.from.clone()).or_default().push(edge);
        }
        Ok(WorkHead {
            at,
            scope: self.scope.clone(),
            rows: nodes
                .into_iter()
                .map(|row| (row.core.id.clone(), row))
                .collect(),
            from,
            into,
        })
    }
}
