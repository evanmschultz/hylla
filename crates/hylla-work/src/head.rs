//! The whole work graph as it stood at one write, read in a few statements.
//!
//! A reader that walks the graph node by node pays one storage call per node
//! and per edge it follows, and a write landing between two of those calls
//! shows it half a change. [`WorkGraph::head`] reads every open row and edge at
//! one pinned snapshot instead, and the walk then runs in memory.

use std::collections::HashMap;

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
    /// The latest write `work.db` records, closes included: it moves on every
    /// write through any handle or process, and on nothing else, so a reader
    /// holding the value it last read knows whether anything changed.
    ///
    /// # Errors
    /// Storage failure.
    pub async fn high_water(&self) -> Result<Snapshot, WorkError> {
        Ok(self.storage.high_water(&self.scope).await?)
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
