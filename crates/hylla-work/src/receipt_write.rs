//! Where the work graph records that an item reached a recipient at a stage.
//! Each (item, recipient, stage) gets one receipt node and its `receipt_of`
//! edge. A stage is recorded once and keeps its first time.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::{ChangeSet, NodeId, SnapshotWindow};
use hylla_storage::{CasDriftCause, CasExpectation, CasIntent, StorageError};

use crate::{
    Author, ReceiptRecord, ReceiptStage, WorkEdgeKind, WorkError, WorkGraph, WorkNode,
    WorkNodeKind, WriteRetry, check_recipients, now_rfc3339, receipt_key,
};

/// What [`WorkGraph::record_receipt`] left in place.
#[derive(Debug, Clone, PartialEq)]
pub struct ReceiptWrite {
    /// The receipt node: the one just written, or the one already there.
    pub node: WorkNode,
    /// Whether this call wrote it.
    pub written: bool,
}

impl WorkGraph {
    /// Records that `item` reached `recipient` at `stage`, written by the
    /// recipient. One node per `(item, recipient, stage)`, never changed: a
    /// second call writes nothing and returns the first, so a stage is
    /// recorded once and every stage's history stays.
    ///
    /// A receipt is its own node, not an edit of the item, so writing one
    /// never changes the item's version under a person about to act on it.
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

    /// All missing receipts land together; existing receipts keep their first timestamp.
    ///
    /// # Errors
    /// Invalid targets, contention exhaustion or storage failure.
    pub async fn record_receipts(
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
                        results.insert(
                            id.clone(),
                            ReceiptWrite {
                                node,
                                written: false,
                            },
                        );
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
                                expected_version_start: at,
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
                for (_, _, node) in missing {
                    results.insert(
                        node.id.clone(),
                        ReceiptWrite {
                            node,
                            written: true,
                        },
                    );
                }
            }
            return Ok(requested
                .iter()
                .map(|(_, id, _)| results.remove(id).expect("receipt partition"))
                .collect());
        }
    }
}
