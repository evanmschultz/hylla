//! The Delivered receipts for the items one slice handed over.
//!
//! The receipt write for a slice is one write, refused whole when one of its
//! items is gone. When the refusal names a requested item and the store holds
//! a version of it closed since this serve's last read, as a delete of its
//! card before or after the send closes it, that item leaves the batch with a
//! warning and the rest are written again without it. Every other refusal
//! stays the slice's failure, an id that never held a row included.
//!
//! On a Legacy file the item left out holds no receipt from this slice. On a
//! Compact file the table stamp does not read the item, so a delete that
//! lands inside the write need not be refused, and the stamp can still land
//! on the item's row.

use hylla_model::NodeId;
use hylla_storage::{CasDriftCause, StorageError};
use hylla_work::{ReceiptStage, WorkError, WorkNodeKind};

use super::{BoardChannelError, Watcher};

impl Watcher {
    /// Records `items` as delivered and returns the ones recorded. An item is
    /// left out only when the writer refuses the batch naming it and the
    /// store holds a version of it closed since this serve's read. An item
    /// edited since is closed and reopened, and the writer does not refuse
    /// it, so it is recorded. An empty batch writes nothing.
    ///
    /// # Errors
    /// A failed receipt write that names no requested item closed since this
    /// serve's read. When whether it does cannot be read, the write's own
    /// failure, and the failed read is logged.
    pub(super) async fn record_delivered(
        &self,
        mut items: Vec<NodeId>,
    ) -> Result<Vec<NodeId>, BoardChannelError> {
        // Each refusal that is not returned drops one item, so the batch's
        // size bounds the writes.
        while !items.is_empty() {
            let written = self
                .work
                .record_receipts(&items, &self.channel.author, ReceiptStage::Delivered)
                .await;
            let error = match written {
                Ok(_) => return Ok(items),
                Err(error) => error,
            };
            let gone = match self.closed_since_read(&items, &error).await {
                Ok(Some(gone)) => gone,
                Ok(None) => return Err(error.into()),
                Err(check) => {
                    tracing::error!(
                        recipient = self.channel.author.as_str(),
                        %check,
                        "whether a refused receipt's item is gone could not be read"
                    );
                    return Err(error.into());
                }
            };
            tracing::warn!(
                recipient = self.channel.author.as_str(),
                item = gone.as_str(),
                %error,
                "an item went and was deleted before its Delivered receipt; it holds none"
            );
            items.retain(|item| item != &gone);
        }
        Ok(items)
    }

    /// The requested item `error` says is gone, when the store holds a version
    /// of it closed after this serve's read. A refusal naming an id with no
    /// such version, never written included, answers `None`.
    async fn closed_since_read(
        &self,
        items: &[NodeId],
        error: &WorkError,
    ) -> Result<Option<NodeId>, WorkError> {
        let id = match error {
            WorkError::Storage(
                StorageError::NodeNotFound { id, .. }
                | StorageError::CasDrift {
                    id,
                    cause: CasDriftCause::TargetAbsent,
                    ..
                },
            ) if items.contains(id) => id,
            _ => return Ok(None),
        };
        // Every queued item was open at the read `last` marks, so a delete of
        // it closed its row after that mark and at or before the latest write.
        // Reading only closes since that mark costs what changed since.
        let (Some(since), Some(kind)) = (self.last, WorkNodeKind::of_id(id)) else {
            return Ok(None);
        };
        let upto = self.work.high_water().await?;
        let closed = self.work.closed_since(kind, since, upto).await?;
        Ok(closed.contains(id).then(|| id.clone()))
    }
}
