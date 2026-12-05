//! Where the work graph records that an item reached a recipient at a stage.
//! A Legacy board file writes one receipt node and its `receipt_of` edge per
//! (item, recipient, stage); a Compact one stamps the stage's time on the
//! (item, recipient) row of its receipt table and writes no node or edge.
//! Either way a stage is recorded once and keeps its first time, until a
//! delete or a purge of the item takes its receipts with it.

use std::collections::{BTreeMap, BTreeSet};

use futures::TryStreamExt;
use hylla_model::{ChangeSet, NodeId, SnapshotWindow};
use hylla_storage::{
    BoardFormat, CasDriftCause, CasExpectation, CasIntent, StorageError, WorkReceiptRow,
    WorkReceiptStage, WorkReceiptStamp,
};

use crate::{
    Author, ReceiptRecord, ReceiptStage, WorkEdgeKind, WorkError, WorkGraph, WorkNode,
    WorkNodeKind, WriteRetry, check_recipients, now_rfc3339, receipt_key,
};

/// What [`WorkGraph::record_receipt`] left in place.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReceiptWrite {
    /// The receipt's id. Legacy: the receipt node's id. Compact: the same id,
    /// made from the (item, recipient, stage) key, with no node behind it.
    pub id: NodeId,
    /// The item the receipt is about.
    pub item: NodeId,
    /// The recipient.
    pub recipient: String,
    /// How far the item got.
    pub stage: ReceiptStage,
    /// When the stage was first recorded, RFC 3339 in UTC. Legacy: the time
    /// on the receipt node. Compact: the stage's time on the table row.
    pub at: String,
    /// Whether this call recorded it. Legacy: this call wrote the node.
    /// Compact: this call stamped the stage on the row.
    pub written: bool,
}

impl WorkGraph {
    /// Records that `item` reached `recipient` at `stage`, written by the
    /// recipient. One receipt per `(item, recipient, stage)`, never changed:
    /// a second call writes nothing and returns the first, so a stage is
    /// recorded once and every stage's history stays.
    ///
    /// A receipt is not an edit of the item, so writing one never changes the
    /// item's version under a person about to act on it.
    ///
    /// # Errors
    /// [`WorkError::BadRecipient`], [`WorkError::IllegalEdge`] for an item
    /// that is not a card, comment, question or answer, a missing item, or
    /// storage failure.
    pub async fn record_receipt(
        &self,
        item: &NodeId,
        recipient: &Author,
        stage: ReceiptStage,
    ) -> Result<ReceiptWrite, WorkError> {
        Ok(self
            .record_receipts(std::slice::from_ref(item), recipient, stage)
            .await?
            .remove(0))
    }

    /// All missing receipts land together; existing receipts keep their first
    /// timestamp. One answer per item asked for, in the order first asked.
    ///
    /// Legacy: receipt nodes and their `receipt_of` edges, landed in one
    /// guarded write. Compact: one stamp call on the receipt table.
    ///
    /// # Errors
    /// Invalid targets, contention exhaustion or storage failure.
    pub async fn record_receipts(
        &self,
        items: &[NodeId],
        recipient: &Author,
        stage: ReceiptStage,
    ) -> Result<Vec<ReceiptWrite>, WorkError> {
        match self.format {
            BoardFormat::Legacy => self.record_receipt_nodes(items, recipient, stage).await,
            BoardFormat::Compact => self.stamp_receipts(items, recipient, stage).await,
            BoardFormat::Lean => Err(crate::lean_not_built("a board receipt")),
        }
    }

    /// Legacy: receipt nodes and their `receipt_of` edges.
    async fn record_receipt_nodes(
        &self,
        items: &[NodeId],
        recipient: &Author,
        stage: ReceiptStage,
    ) -> Result<Vec<ReceiptWrite>, WorkError> {
        let name = recipient.as_str().to_owned();
        check_recipients(std::slice::from_ref(&name))?;
        let mut unique = BTreeSet::new();
        let mut requested = Vec::new();
        for item in items {
            let to = self.read_node(item).await?.kind;
            if !WorkEdgeKind::ReceiptOf.admits(WorkNodeKind::Receipt, to) {
                return Err(WorkError::IllegalEdge {
                    edge: WorkEdgeKind::ReceiptOf,
                    from: WorkNodeKind::Receipt,
                    to,
                });
            }
            if unique.insert(item.clone()) {
                let key = receipt_key(item.as_str(), &name, stage);
                requested.push((item.clone(), self.id_for(WorkNodeKind::Receipt, &key)?, key));
            }
        }
        let retry = WriteRetry::new(self.lock);
        loop {
            let mut results = BTreeMap::new();
            let mut missing = Vec::new();
            for (item, id, key) in &requested {
                match self.read_node(id).await {
                    Ok(node) => {
                        results.insert(id.clone(), receipt_write(item, node, false)?);
                    }
                    Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => {
                        let mut node = WorkNode::fresh(
                            id.clone(),
                            WorkNodeKind::Receipt,
                            recipient.clone(),
                            stage.as_str().to_owned(),
                        );
                        node.receipt = Some(ReceiptRecord {
                            to: name.clone(),
                            stage,
                            at: now_rfc3339().map_err(|reason| WorkError::Clock { reason })?,
                        });
                        self.identify(&mut node).await?;
                        missing.push((item.clone(), key.clone(), node));
                    }
                    Err(error) => return Err(error),
                }
            }
            if let Some((_, _, first)) = missing.first() {
                let (_, landed) = self
                    .land_forward(|at| {
                        let window = SnapshotWindow::open(at);
                        let nodes = missing
                            .iter()
                            .map(|(_, key, node)| self.row(node, key, window))
                            .collect::<Result<Vec<_>, _>>()?;
                        let edges = missing
                            .iter()
                            .map(|(item, _, node)| {
                                self.edge(&node.id, WorkEdgeKind::ReceiptOf, item, window)
                            })
                            .collect();
                        Ok((
                            ChangeSet {
                                scope: self.scope.clone(),
                                evict_file_paths: Vec::new(),
                                nodes,
                                edges,
                            },
                            CasExpectation {
                                node_id: first.id.clone(),
                                expected_snapshot_start: at,
                                intent: CasIntent::CreateGroup {
                                    anchors: BTreeMap::new(),
                                    moves: BTreeMap::new(),
                                },
                            },
                        ))
                    })
                    .await?;
                match landed {
                    Ok(_) => {}
                    Err(StorageError::CasDrift {
                        id,
                        cause: CasDriftCause::AnchorDrift,
                        ..
                    }) if missing.iter().any(|(_, _, node)| node.id == id) && retry.again() => {
                        continue;
                    }
                    Err(error) => return Err(error.into()),
                }
                for (item, _, node) in missing {
                    results.insert(node.id.clone(), receipt_write(&item, node, true)?);
                }
            }
            return Ok(requested
                .iter()
                .map(|(_, id, _)| results.remove(id).expect("receipt partition"))
                .collect());
        }
    }

    /// Compact: the same checks as Legacy, then one stamp call on the receipt
    /// table. A stage this call did not stamp answers with the time the row
    /// already holds for it.
    async fn stamp_receipts(
        &self,
        items: &[NodeId],
        recipient: &Author,
        stage: ReceiptStage,
    ) -> Result<Vec<ReceiptWrite>, WorkError> {
        let name = recipient.as_str().to_owned();
        check_recipients(std::slice::from_ref(&name))?;
        let mut unique = BTreeSet::new();
        let mut requested = Vec::new();
        for item in items {
            let to = self.read_node(item).await?.kind;
            if !WorkEdgeKind::ReceiptOf.admits(WorkNodeKind::Receipt, to) {
                return Err(WorkError::IllegalEdge {
                    edge: WorkEdgeKind::ReceiptOf,
                    from: WorkNodeKind::Receipt,
                    to,
                });
            }
            if unique.insert(item.clone()) {
                let key = receipt_key(item.as_str(), &name, stage);
                requested.push((item.clone(), self.id_for(WorkNodeKind::Receipt, &key)?));
            }
        }
        if requested.is_empty() {
            return Ok(Vec::new());
        }
        let at = now_rfc3339().map_err(|reason| WorkError::Clock { reason })?;
        let stamps: Vec<WorkReceiptStamp> = requested
            .iter()
            .map(|(item, _)| WorkReceiptStamp {
                item: item.clone(),
                recipient: name.clone(),
                stage: table_stage(stage),
                at: at.clone(),
            })
            .collect();
        let stamped = self
            .storage
            .stamp_work_receipts(&self.scope, &stamps)
            .await?;
        if stamped.written.len() != requested.len() {
            return Err(WorkError::Corrupt {
                id: requested[0].1.clone(),
                reason: format!(
                    "the receipt table answered {} stamps for {}",
                    stamped.written.len(),
                    requested.len()
                ),
            });
        }
        let kept: Vec<NodeId> = requested
            .iter()
            .zip(&stamped.written)
            .filter(|(_, written)| !**written)
            .map(|((item, _), _)| item.clone())
            .collect();
        let mut first = BTreeMap::new();
        if !kept.is_empty() {
            let rows: Vec<WorkReceiptRow> = self
                .storage
                .work_receipts_of_items(&self.scope, &kept)
                .try_collect()
                .await?;
            for row in rows {
                if row.recipient != name {
                    continue;
                }
                if let Some(time) = stage_time(&row, stage) {
                    first.insert(row.item.clone(), time.to_owned());
                }
            }
        }
        requested
            .into_iter()
            .zip(stamped.written)
            .map(|((item, id), written)| -> Result<ReceiptWrite, WorkError> {
                let at = if written {
                    at.clone()
                } else {
                    first.remove(&item).ok_or_else(|| WorkError::Corrupt {
                        id: id.clone(),
                        reason: "a stage the receipt table kept has no time on its row".to_owned(),
                    })?
                };
                Ok(ReceiptWrite {
                    id,
                    item,
                    recipient: name.clone(),
                    stage,
                    at,
                    written,
                })
            })
            .collect()
    }
}

/// A receipt node, read back or just written, as the write's answer.
///
/// # Errors
/// [`WorkError::Corrupt`] for a node with no receipt record.
fn receipt_write(item: &NodeId, node: WorkNode, written: bool) -> Result<ReceiptWrite, WorkError> {
    let record = node.receipt.ok_or_else(|| WorkError::Corrupt {
        id: node.id.clone(),
        reason: "a receipt node carries no record".to_owned(),
    })?;
    Ok(ReceiptWrite {
        id: node.id,
        item: item.clone(),
        recipient: record.to,
        stage: record.stage,
        at: record.at,
        written,
    })
}

/// The storage port's name for `stage`.
fn table_stage(stage: ReceiptStage) -> WorkReceiptStage {
    match stage {
        ReceiptStage::Delivered => WorkReceiptStage::Delivered,
        ReceiptStage::Received => WorkReceiptStage::Received,
        ReceiptStage::Pushed => WorkReceiptStage::Pushed,
    }
}

/// The time `row` holds for `stage`, if it holds one.
fn stage_time(row: &WorkReceiptRow, stage: ReceiptStage) -> Option<&str> {
    match stage {
        ReceiptStage::Delivered => row.delivered_at.as_deref(),
        ReceiptStage::Received => row.received_at.as_deref(),
        ReceiptStage::Pushed => row.pushed_at.as_deref(),
    }
}
