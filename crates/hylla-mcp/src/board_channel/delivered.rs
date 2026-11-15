//! The Delivered receipts for the items one slice handed over.
//!
//! The receipt write for a slice is one write, refused whole when one of its
//! items is gone. An item whose card was deleted after it went holds nothing a
//! receipt can hang on, so it leaves the batch with a warning and the rest are
//! recorded. Every other refusal stays the slice's failure, an id that never
//! held a row included.

use hylla_model::NodeId;
use hylla_storage::{CasDriftCause, StorageError};
use hylla_work::{ReceiptStage, WorkError, WorkNodeKind};

use super::{BoardChannelError, Watcher};

impl Watcher {
    /// Records `items` as delivered and returns the ones recorded: every item
    /// but those closed since this serve read them. An empty batch writes
    /// nothing.
    ///
    /// # Errors
    /// A failed receipt write that names no requested item closed since this
    /// serve's read.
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
