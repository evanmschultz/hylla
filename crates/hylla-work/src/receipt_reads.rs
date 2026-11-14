//! Where the work graph answers two questions about receipts: which receipts
//! an item has, and which items a reader has received. Both are read from
//! receipt nodes and their `receipt_of` edges. Code that treats a receipt as
//! a member of the graph (what a card's change count includes, what a purge
//! or a delete closes, the route projection) reads those nodes itself.

use std::collections::{BTreeMap, HashMap};

use futures::TryStreamExt;
use hylla_model::{Edge, Node, NodeId, Snapshot};
use hylla_storage::StorageError;

use crate::head::WorkHead;
use crate::{Receipt, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind, decode};

impl WorkGraph {
    /// Every receipt on each of `items` at HEAD, by item; an item with none
    /// maps to an empty list.
    ///
    /// Every format: receipt nodes found through their `receipt_of` edges.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn receipts_of(
        &self,
        items: &[NodeId],
    ) -> Result<BTreeMap<NodeId, Vec<Receipt>>, WorkError> {
        let mut out = BTreeMap::new();
        for item in items {
            let mut list = Vec::new();
            for id in self.sources_into(item, WorkEdgeKind::ReceiptOf).await? {
                list.push(receipt_from(item, self.read_node(&id).await?)?);
            }
            out.insert(item.clone(), list);
        }
        Ok(out)
    }

    /// Of `ids`, in the order given, those no name in `recipients` has a
    /// Received receipt on at `at`; an id in `provenance_ids` stays whatever
    /// its receipts say. The receipt rows read go into `receipt_rows` when
    /// given, with the read's timings and its edge and row counts.
    ///
    /// Every format: `receipt_of` edges by recipient, then their receipt nodes.
    pub(crate) async fn without_received(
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
}

impl WorkHead {
    /// The receipts on `item`, in the order they were written.
    ///
    /// Every format: receipt nodes held here through their `receipt_of` edges.
    ///
    /// # Errors
    /// A receipt edge from a node with no open row, or a malformed row.
    pub fn receipts_of(&self, item: &NodeId) -> Result<Vec<Receipt>, WorkError> {
        self.sources_into(item, WorkEdgeKind::ReceiptOf)
            .iter()
            .map(|id| receipt_from(item, self.node(id)?))
            .collect()
    }

    /// Hands `visit` every receipt held here on an item also held here, with
    /// its receipt node's id, in receipt id order.
    ///
    /// Every format: receipt nodes held here and their `receipt_of` edges.
    ///
    /// # Errors
    /// A malformed row, or the first error `visit` returns.
    pub(crate) fn each_receipt(
        &self,
        mut visit: impl FnMut(&NodeId, Receipt) -> Result<(), WorkError>,
    ) -> Result<(), WorkError> {
        for id in self.ids_of(WorkNodeKind::Receipt) {
            for edge in self.edges_from(&id)? {
                if edge.kind != WorkEdgeKind::ReceiptOf || !self.ids_contains(&edge.to) {
                    continue;
                }
                visit(&id, receipt_from(&edge.to, self.node(&id)?)?)?;
            }
        }
        Ok(())
    }
}

/// A receipt node read back with the item its edge names.
pub(crate) fn receipt_from(item: &NodeId, node: WorkNode) -> Result<Receipt, WorkError> {
    let record = node.receipt.ok_or_else(|| WorkError::Corrupt {
        id: node.id.clone(),
        reason: "a receipt_of edge starts at a node that is not a receipt".to_owned(),
    })?;
    Ok(Receipt {
        id: node.id,
        item: item.clone(),
        to: record.to,
        stage: record.stage,
        at: record.at,
    })
}
