//! The pieces port: what the board declares, and what each piece may show.

use async_trait::async_trait;
use hylla_model::{HashHex, NodeId, Snapshot};

use crate::error::PortError;

/// The board's embedding declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Declared {
    /// Board embedding is off.
    Off,
    /// The declared model, usable with the stored vectors' width.
    Usable { generation: String },
    /// The declared model's width differs from what the store can hold.
    WidthDiffers { reason: String },
}

/// One piece as policy sees it now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PieceNow {
    /// Closed, deleted, or moved on to a newer version.
    Gone,
    /// Policy holds it back for a while, for example a private column.
    Held { reason: String },
    /// Held until a setting changes, for example the switch for comments.
    /// It is read again only after [`Pieces::parked_lifted`] turns true.
    Parked { reason: String },
    /// The text that may be sent, and its fingerprint.
    Allowed { text: String, fingerprint: HashHex },
}

#[async_trait]
pub trait Pieces: Send + Sync {
    async fn declared(&self) -> Result<Declared, PortError>;

    /// The policy revision. Any change of who may see what moves it.
    async fn revision(&self) -> Result<u64, PortError>;

    /// Checks permission with the same revision counter that cleared the text.
    async fn still_allowed(&self, revision: u64, _generation: &str) -> Result<bool, PortError> {
        Ok(self.revision().await? == revision)
    }

    async fn read(&self, node_id: &NodeId, snapshot_start: Snapshot)
    -> Result<PieceNow, PortError>;

    /// Whether the setting that parks pieces now lets them be read again.
    async fn parked_lifted(&self) -> Result<bool, PortError>;
}
