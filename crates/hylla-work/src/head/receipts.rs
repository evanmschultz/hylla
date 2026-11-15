//! The receipts a head holds on a Compact board file: the rows of the file's
//! receipt table, one per item and recipient, kept by item, then recipient.
//! A Legacy head holds none here; its receipts are receipt nodes among its
//! rows.
//!
//! A row is a monotone fact while its item is open: a stage time once recorded
//! stays, and the row carries one change number, its latest stage's. A row
//! read after a head's pin can therefore carry a stage written later. A head
//! keeps every stage it has read and counts a row's change no later than its
//! own pin. A delete or a purge removes an item's rows in the write that
//! closes it, and a head moved past that write drops the rows it held of the
//! item. A move, an edit or an archive opens the item again in the same
//! write, so its rows stay.
//!
//! So on a Compact file a head's receipt reads are not bounded by its pin:
//! `hold_receipts_of`, `hold_every_receipt` and a refresh read every stage
//! recorded, at the pin or after. That changes two things. The
//! receipts a head shows on an item can include a stage recorded after its
//! pin. A card's change mark counts such a later row, at the pin and no
//! later. It changes nothing else. A stage once recorded stays, and a head
//! shows no stage an item does not have, so a read that passes over an item
//! for a held Received stage by one of the reader's names passes over only
//! an item that name received. A Legacy head reads its receipts at its pin.

use std::collections::BTreeMap;
use std::sync::Arc;

use futures::TryStreamExt;
use hylla_model::{NodeId, Snapshot};
use hylla_storage::{BoardFormat, WorkReceiptRow};

use super::WorkHead;
use crate::{Receipt, ReceiptStage, WorkError, WorkGraph, WorkNodeKind, receipt_key};

/// One held row and the receipts it reads as.
#[derive(Clone)]
struct HeldRow {
    row: WorkReceiptRow,
    receipts: Vec<Receipt>,
}

/// A head's receipt rows by item, then recipient; `None` on a Legacy file.
#[derive(Clone)]
pub(crate) struct HeldReceipts(Option<Arc<BTreeMap<NodeId, BTreeMap<String, HeldRow>>>>);

/// Rows read and turned into receipts, not yet held: what a head moving
/// forward folds in once every read has succeeded.
pub(crate) struct StagedReceipts(Vec<HeldRow>);

impl HeldReceipts {
    /// No rows; on a Compact file, an empty table.
    pub(crate) fn empty(format: BoardFormat) -> Self {
        Self((format == BoardFormat::Compact).then(Arc::default))
    }

    /// Whether these are a Compact file's rows.
    pub(crate) fn is_compact(&self) -> bool {
        self.0.is_some()
    }

    /// `rows` merged with what is held, each as the receipts it reads as.
    /// Nothing is held yet, so a failure leaves the head as it was.
    ///
    /// # Errors
    /// A row whose receipt id cannot be made.
    pub(crate) fn stage(
        &self,
        work: &WorkGraph,
        rows: Vec<WorkReceiptRow>,
    ) -> Result<StagedReceipts, WorkError> {
        let Some(held) = self.0.as_ref() else {
            return Ok(StagedReceipts(Vec::new()));
        };
        let mut folded: BTreeMap<(NodeId, String), WorkReceiptRow> = BTreeMap::new();
        for row in rows {
            let key = (row.item.clone(), row.recipient.clone());
            let earlier = folded.remove(&key).or_else(|| {
                held.get(&row.item)
                    .and_then(|by| by.get(&row.recipient))
                    .map(|kept| kept.row.clone())
            });
            let row = match earlier {
                Some(earlier) => merged(earlier, row),
                None => row,
            };
            folded.insert(key, row);
        }
        let mut staged = Vec::with_capacity(folded.len());
        for row in folded.into_values() {
            let receipts = receipts_of_row(work, &row)?;
            staged.push(HeldRow { row, receipts });
        }
        Ok(StagedReceipts(staged))
    }

    /// Holds what [`stage`](Self::stage) made.
    pub(crate) fn commit(&mut self, staged: StagedReceipts) {
        let Some(held) = self.0.as_mut() else {
            return;
        };
        if staged.0.is_empty() {
            return;
        }
        let held = Arc::make_mut(held);
        for kept in staged.0 {
            held.entry(kept.row.item.clone())
                .or_default()
                .insert(kept.row.recipient.clone(), kept);
        }
    }

    /// Drops the rows held on `items`, which the head no longer holds: the
    /// write that closed them removed their rows from the table. Copies the
    /// shared map only when one of them has a row.
    pub(crate) fn forget(&mut self, items: &[NodeId]) {
        let Some(held) = self.0.as_mut() else {
            return;
        };
        if !items.iter().any(|item| held.contains_key(item)) {
            return;
        }
        let held = Arc::make_mut(held);
        for item in items {
            held.remove(item);
        }
    }

    /// The receipts held on `item`, earliest written first; `None` on Legacy.
    fn of_item(&self, item: &NodeId) -> Option<Vec<Receipt>> {
        let held = self.0.as_ref()?;
        let mut list: Vec<Receipt> = held
            .get(item)
            .into_iter()
            .flat_map(BTreeMap::values)
            .flat_map(|kept| kept.receipts.iter().cloned())
            .collect();
        sort_written(&mut list);
        Some(list)
    }

    /// Every receipt held, in receipt id order; `None` on Legacy.
    fn every(&self) -> Option<Vec<Receipt>> {
        let held = self.0.as_ref()?;
        let mut list: Vec<Receipt> = held
            .values()
            .flat_map(BTreeMap::values)
            .flat_map(|kept| kept.receipts.iter().cloned())
            .collect();
        list.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        Some(list)
    }

    /// The latest change among `item`'s rows, none counted above `at`;
    /// `None` on Legacy or for an item with no row.
    fn touched(&self, item: &NodeId, at: Snapshot) -> Option<Snapshot> {
        self.0
            .as_ref()?
            .get(item)?
            .values()
            .map(|kept| kept.row.seq.min(at))
            .max()
    }
}

impl WorkHead {
    /// On a Compact file, reads and holds the receipt rows of `items`.
    /// Nothing is read on Legacy, or for no items.
    ///
    /// # Errors
    /// Storage failure, or a row whose receipt id cannot be made.
    pub(crate) async fn hold_receipts_of(
        &mut self,
        work: &WorkGraph,
        items: &[NodeId],
    ) -> Result<(), WorkError> {
        if !self.receipts.is_compact() || items.is_empty() {
            return Ok(());
        }
        let rows = work.receipt_rows_of(items).await?;
        let staged = self.receipts.stage(work, rows)?;
        self.receipts.commit(staged);
        Ok(())
    }

    /// On a Compact file, reads and holds every receipt row of the board.
    /// Nothing is read on Legacy.
    ///
    /// # Errors
    /// Storage failure, or a row whose receipt id cannot be made.
    pub(crate) async fn hold_every_receipt(&mut self, work: &WorkGraph) -> Result<(), WorkError> {
        if !self.receipts.is_compact() {
            return Ok(());
        }
        // Every number the table writes is above the least one.
        let rows: Vec<WorkReceiptRow> = work
            .storage
            .work_receipts_changed_since(&self.scope, Snapshot::new(i64::MIN))
            .try_collect()
            .await?;
        let staged = self.receipts.stage(work, rows)?;
        self.receipts.commit(staged);
        Ok(())
    }

    /// The table's receipts on `item`, earliest written first; `None` on a
    /// Legacy file, whose receipts are nodes.
    pub(crate) fn table_receipts_of(&self, item: &NodeId) -> Option<Vec<Receipt>> {
        self.receipts.of_item(item)
    }

    /// Every receipt in the table rows held here, in receipt id order; `None`
    /// on a Legacy file, whose receipts are nodes.
    pub(crate) fn table_receipts(&self) -> Option<Vec<Receipt>> {
        self.receipts.every()
    }

    /// The latest change among the table rows held on `item`, counted no
    /// later than this head's pin; `None` on Legacy or for no row.
    pub(crate) fn table_touched(&self, item: &NodeId) -> Option<Snapshot> {
        self.receipts.touched(item, self.at)
    }
}

/// A row with a later read of it: each stage keeps its first time, and the
/// change number is the later of the two.
fn merged(earlier: WorkReceiptRow, later: WorkReceiptRow) -> WorkReceiptRow {
    WorkReceiptRow {
        delivered_at: earlier.delivered_at.or(later.delivered_at),
        received_at: earlier.received_at.or(later.received_at),
        pushed_at: earlier.pushed_at.or(later.pushed_at),
        seq: earlier.seq.max(later.seq),
        item: later.item,
        recipient: later.recipient,
    }
}

/// The receipts one row reads as, one per stage time it has, each with the
/// id the receipt node for that stage has on a Legacy file.
///
/// # Errors
/// A receipt id [`WorkGraph::id_for`] refuses.
pub(crate) fn receipts_of_row(
    work: &WorkGraph,
    row: &WorkReceiptRow,
) -> Result<Vec<Receipt>, WorkError> {
    let mut out = Vec::new();
    for (stage, at) in [
        (ReceiptStage::Delivered, &row.delivered_at),
        (ReceiptStage::Received, &row.received_at),
        (ReceiptStage::Pushed, &row.pushed_at),
    ] {
        let Some(at) = at else {
            continue;
        };
        let key = receipt_key(row.item.as_str(), &row.recipient, stage);
        out.push(Receipt {
            id: work.id_for(WorkNodeKind::Receipt, &key)?,
            item: row.item.clone(),
            to: row.recipient.clone(),
            stage,
            at: at.clone(),
        });
    }
    Ok(out)
}

/// Earliest written first, receipt id breaking a tie, as a Legacy head lists
/// a node's receipts. A row keeps only its latest stage's change number, so
/// each stage's recorded time stands for when it was written; a time that
/// does not read as RFC 3339 sorts first.
fn sort_written(list: &mut [Receipt]) {
    list.sort_by_cached_key(|receipt| {
        (
            time::OffsetDateTime::parse(
                &receipt.at,
                &time::format_description::well_known::Rfc3339,
            )
            .ok(),
            receipt.id.clone(),
        )
    });
}
