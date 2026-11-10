//! Current Work delivery and bell state, independent of graph snapshots.

use hylla_model::NodeId;
use serde::{Deserialize, Serialize};

/// A delivery stage is literal state, not an ordering between acknowledgments.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkReceiptStage {
    Delivered,
    Received,
    Pushed,
}

impl WorkReceiptStage {
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Delivered => "delivered",
            Self::Received => "received",
            Self::Pushed => "pushed",
        }
    }
}

/// First acknowledgment for one literal item/recipient/stage key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkReceiptMetadata {
    pub id: NodeId,
    pub uuid: String,
    pub item: NodeId,
    pub recipient: String,
    pub stage: WorkReceiptStage,
    pub author_id: Option<String>,
    pub at: String,
}

/// Current bell entry. The Work domain validates the notice payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkNoticeMetadata {
    pub id: NodeId,
    pub uuid: String,
    pub key: String,
    pub record: serde_json::Value,
}

/// One atomic metadata read; its revision is never a graph snapshot.
#[derive(Debug, Clone, Default)]
pub struct WorkCurrentMetadata {
    pub revision: i64,
    pub receipts: Vec<WorkReceiptMetadata>,
    pub notices: Vec<WorkNoticeMetadata>,
}

/// Atomic, first-write-wins receipt result.
#[derive(Debug, Clone)]
pub struct WorkReceiptMetadataWrite {
    pub receipt: WorkReceiptMetadata,
    pub written: bool,
}

/// Bell updates apply to current state under the writer lock.
#[derive(Debug, Clone)]
pub enum WorkNoticeMutation {
    Add(WorkNoticeMetadata),
    Read(Vec<String>),
    Clear(Vec<String>),
}
