//! Where the work graph answers two questions about receipts: which receipts
//! an item has, and which items a reader has received. A Legacy board file
//! answers from receipt nodes and their `receipt_of` edges; a Compact one
//! from its receipt table, whose rows a head holds for the items it reads.
//! What a card's change count includes is read where that count is made:
//! on Legacy from the receipt nodes on its items, on Compact from the table
//! rows a head holds (`table_touched`). The route projection, which treats a
//! receipt node as a member of the graph, reads those nodes itself. A delete
//! or a purge takes an item's receipts with it on either format: on Legacy
//! it closes the receipt nodes and edges with the item, on Compact the same
//! write removes the item's table rows, and a head drops the rows it held of
//! an item it no longer holds.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use futures::TryStreamExt;
use hylla_model::{Edge, Node, NodeId, Snapshot};
use hylla_storage::{BoardFormat, StorageError, WorkReceiptRow};

use crate::head::WorkHead;
use crate::head::receipts::receipts_of_row;
use crate::{Receipt, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind, decode};

impl WorkGraph {
    /// Every receipt on each of `items` at HEAD, by item; an item with none
    /// maps to an empty list. Each list is in receipt id order.
    ///
    /// Legacy: receipt nodes found through their `receipt_of` edges. Compact:
    /// the table's rows of `items`, each receipt with the id its node has on
    /// Legacy. A row holds every stage recorded when it is read, so a caller
    /// that sets this answer beside a read pinned earlier can see a stage
    /// recorded after that pin. A stage once recorded stays while its item is
    /// open.
    ///
    /// # Errors
    /// Malformed row or storage failure.
    pub async fn receipts_of(
        &self,
        items: &[NodeId],
    ) -> Result<BTreeMap<NodeId, Vec<Receipt>>, WorkError> {
        if self.format == BoardFormat::Compact {
            let mut out: BTreeMap<NodeId, Vec<Receipt>> = items
                .iter()
                .map(|item| (item.clone(), Vec::new()))
                .collect();
            for row in self.receipt_rows_of(items).await? {
                if let Some(list) = out.get_mut(&row.item) {
                    list.extend(receipts_of_row(self, &row)?);
                }
            }
            for list in out.values_mut() {
                list.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
            }
            return Ok(out);
        }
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

    /// The receipt table rows of `items` on a Compact file, each item asked
    /// for once. The read takes no pin: each row holds every stage recorded
    /// when it is read, whatever pin the caller reads its other rows at. A
    /// stage once recorded stays while its item is open, so a later read of
    /// an open item's row never has fewer stages.
    ///
    /// # Errors
    /// Storage failure, which on a Legacy file is the refusal to read a table
    /// it does not have.
    pub(crate) async fn receipt_rows_of(
        &self,
        items: &[NodeId],
    ) -> Result<Vec<WorkReceiptRow>, WorkError> {
        if items.is_empty() {
            return Ok(Vec::new());
        }
        let items: Vec<NodeId> = items
            .iter()
            .cloned()
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        Ok(self
            .storage
            .work_receipts_of_items(&self.scope, &items)
            .try_collect()
            .await?)
    }

    /// Of `ids`, in the order given, those no name in `recipients` has a
    /// Received receipt on; an id in `provenance_ids` stays whatever its
    /// receipts say. The read's timings and its edge and row counts come back
    /// with them.
    ///
    /// Legacy: the receipts at `at`: `receipt_of` edges by recipient, then
    /// their receipt nodes, which go into `receipt_rows` when given. Compact:
    /// the table's rows of `ids`; no edge is read, the node read takes no
    /// time, and `receipt_rows` gets nothing.
    ///
    /// On Compact the receipt read is not bounded by `at`: the rows hold
    /// every stage recorded, at `at` or after. So an id one of `recipients`
    /// has a Received stage on leaves the answer even when that stage was
    /// recorded after `at`. Nothing else differs from a read at `at`: an id
    /// no name in `recipients` has received always stays, a Delivered or
    /// Pushed stage or another recipient's Received takes nothing out, and a
    /// stage once recorded stays.
    pub(crate) async fn without_received(
        &self,
        ids: Vec<NodeId>,
        recipients: &[String],
        at: Snapshot,
        provenance_ids: &std::collections::HashSet<NodeId>,
        receipt_rows: Option<&mut HashMap<NodeId, Node>>,
    ) -> Result<(Vec<NodeId>, [std::time::Duration; 3], [usize; 2]), WorkError> {
        if self.format == BoardFormat::Compact {
            let started = std::time::Instant::now();
            let rows = self.receipt_rows_of(&ids).await?;
            let row_time = started.elapsed();
            let started = std::time::Instant::now();
            let mut received: std::collections::HashSet<NodeId> = rows
                .iter()
                .filter(|row| row.received_at.is_some() && recipients.contains(&row.recipient))
                .map(|row| row.item.clone())
                .collect();
            received.retain(|id| !provenance_ids.contains(id));
            return Ok((
                ids.into_iter()
                    .filter(|id| !received.contains(id))
                    .collect(),
                [row_time, std::time::Duration::ZERO, started.elapsed()],
                [0, rows.len()],
            ));
        }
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
    /// Legacy: receipt nodes held here through their `receipt_of` edges, by
    /// the write that added each, receipt id breaking a tie. Compact: the
    /// table rows held here, by each stage's recorded time, receipt id
    /// breaking a tie.
    ///
    /// # Errors
    /// A receipt edge from a node with no open row, or a malformed row.
    pub fn receipts_of(&self, item: &NodeId) -> Result<Vec<Receipt>, WorkError> {
        if let Some(list) = self.table_receipts_of(item) {
            return Ok(list);
        }
        self.sources_into(item, WorkEdgeKind::ReceiptOf)
            .iter()
            .map(|id| receipt_from(item, self.node(id)?))
            .collect()
    }

    /// Hands `visit` every receipt held here on an item also held here, with
    /// its receipt node's id, in receipt id order.
    ///
    /// Legacy: receipt nodes held here and their `receipt_of` edges. Compact:
    /// the table rows held here, each receipt with the id its node has on
    /// Legacy.
    ///
    /// # Errors
    /// A malformed row, or the first error `visit` returns.
    pub(crate) fn each_receipt(
        &self,
        mut visit: impl FnMut(&NodeId, Receipt) -> Result<(), WorkError>,
    ) -> Result<(), WorkError> {
        if let Some(every) = self.table_receipts() {
            for receipt in every {
                if self.ids_contains(&receipt.item) {
                    let id = receipt.id.clone();
                    visit(&id, receipt)?;
                }
            }
            return Ok(());
        }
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
