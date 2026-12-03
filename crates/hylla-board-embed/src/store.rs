//! The store port: the lease, the generation, the queue and publication.
//!
//! The store reads its own clock for every write and every due check, so a
//! worker only ever hands it delays.

use async_trait::async_trait;
use hylla_model::{HashHex, NodeId, Snapshot};

use crate::error::{Fenced, PortError};
use crate::model::TextResult;

/// The right to write: the owner, the epoch its claim got, and when its
/// lease ends on the store's clock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fence {
    pub owner: String,
    pub epoch: u64,
    pub lease_until_ms: i64,
}

/// Where a change of model stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    /// Vectors of an earlier model are being deleted.
    Closing,
    /// Text written before the queue existed is being queued.
    Filling,
    /// Only the queue's own rows are left to embed.
    Idle,
}

/// The store's row for the board, as the worker needs it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoreState {
    /// Who holds the lease, and when it ends on the store's clock.
    pub owner: Option<String>,
    pub lease_until_ms: Option<i64>,
    pub generation: Option<String>,
    pub vectors_valid: bool,
    pub phase: Phase,
    /// Set while the provider is paused.
    pub provider_failure: Option<String>,
    /// Failed provider probes since the last success.
    pub provider_failures: u64,
    /// When the provider may be tried again, on the store's clock.
    pub provider_next_probe_ms: Option<i64>,
}

/// One page of a close or a fill.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Page {
    /// Whether another page may find more.
    pub more: bool,
}

/// A piece that waits in the queue and is due now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Waiting {
    pub node_id: NodeId,
    pub snapshot_start: Snapshot,
    /// Failed tries counted so far.
    pub tries: u32,
}

/// The model's answer for one piece, tied to the text it was made from.
#[derive(Debug, Clone, PartialEq)]
pub struct PieceResult {
    pub node_id: NodeId,
    pub snapshot_start: Snapshot,
    pub fingerprint: HashHex,
    pub result: TextResult,
}

/// One failed try of a piece whose own text the model refused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PieceFailure {
    pub node_id: NodeId,
    pub snapshot_start: Snapshot,
    pub fingerprint: HashHex,
    pub error: String,
    pub retry_in_ms: i64,
    /// At this many tries the store marks the piece failed.
    pub max_tries: u32,
}

/// The pieces of one page that were not sent, and what becomes of each.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SetAside {
    /// Due again `retry_in_ms` from the store's time.
    pub held: Vec<Waiting>,
    pub retry_in_ms: i64,
    /// Due again only after [`Store::unpark`].
    pub parked: Vec<Waiting>,
    /// No longer embedded at this version: their queue rows go.
    pub gone: Vec<Waiting>,
}

impl SetAside {
    pub fn is_empty(&self) -> bool {
        self.held.is_empty() && self.parked.is_empty() && self.gone.is_empty()
    }
}

/// What one publication wrote.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Published {
    pub embedded: u64,
    pub too_long: u64,
    /// Pieces whose text changed or went since they were read.
    pub changed: u64,
    /// Pieces that no longer wait in the queue.
    pub not_queued: u64,
}

/// The store the worker drains. Every fenced call checks the fence and the
/// generation in its own transaction and refuses with nothing written.
#[async_trait]
pub trait Store: Send + Sync {
    /// Checks the current fence, generation and remaining lease without renewing.
    async fn admits(
        &self,
        fence: &Fence,
        generation: &str,
        minimum_ms: u64,
    ) -> Result<bool, PortError>;

    /// Claims an unowned or ended lease. `None` while any lease is live.
    async fn claim(&self, owner: &str, lease_ms: i64) -> Result<Option<Fence>, PortError>;

    /// Extends a live lease to `lease_ms` past the store's time.
    async fn renew(&self, fence: &Fence, lease_ms: i64) -> Result<Fenced<Fence>, PortError>;

    /// Gives the lease up if the fence still holds it.
    async fn release(&self, fence: &Fence) -> Result<(), PortError>;

    /// Gives the lease up if `owner` holds it, at any epoch: the lease a
    /// claim wrote whose answer never reached its worker. Each worker has an
    /// owner of its own, so no other worker's lease matches.
    async fn release_owner(&self, owner: &str) -> Result<(), PortError>;

    async fn state(&self) -> Result<StoreState, PortError>;

    /// Sets the model. A different one starts the close.
    async fn begin_generation(
        &self,
        fence: &Fence,
        generation: &str,
    ) -> Result<Fenced<()>, PortError>;

    async fn close_page(
        &self,
        fence: &Fence,
        generation: &str,
        limit: u32,
    ) -> Result<Fenced<Page>, PortError>;

    async fn fill_page(
        &self,
        fence: &Fence,
        generation: &str,
        limit: u32,
    ) -> Result<Fenced<Page>, PortError>;

    /// Up to `limit` waiting pieces that are due now.
    async fn queue_page(&self, limit: u32) -> Result<Vec<Waiting>, PortError>;

    /// Writes one batch of results and settles their queue rows together.
    async fn publish(
        &self,
        fence: &Fence,
        generation: &str,
        results: Vec<PieceResult>,
    ) -> Result<Fenced<Published>, PortError>;

    /// Counts one failed try of a piece.
    async fn piece_failed(
        &self,
        fence: &Fence,
        generation: &str,
        failure: PieceFailure,
    ) -> Result<Fenced<()>, PortError>;

    /// Sets a page's unsent pieces aside in one write, counting no try:
    /// held ones wait, parked ones wait for [`Store::unpark`], gone ones
    /// leave the queue. A piece no longer waiting is left as it is.
    async fn set_aside(
        &self,
        fence: &Fence,
        generation: &str,
        aside: &SetAside,
    ) -> Result<Fenced<()>, PortError>;

    /// Makes every parked piece due now, and says how many there were. With
    /// none parked it writes nothing and takes no write lock.
    async fn unpark(&self, fence: &Fence, generation: &str) -> Result<Fenced<u64>, PortError>;

    /// Puts the one piece that failed longest ago, when that is
    /// `older_than_ms` or more, back to waiting, due now, with one try given
    /// back, so one more failure fails it again. Says how many: 0 or 1.
    /// The worker asks only on a turn that found no piece due, so the woken
    /// piece is sent alone. With none due it writes nothing and takes no
    /// write lock.
    async fn retry_stale(
        &self,
        fence: &Fence,
        generation: &str,
        older_than_ms: i64,
    ) -> Result<Fenced<u64>, PortError>;

    /// Pauses the provider for `retry_in_ms` and counts one failed probe.
    /// No piece's tries change.
    async fn provider_failed(
        &self,
        fence: &Fence,
        generation: &str,
        reason: &str,
        retry_in_ms: i64,
    ) -> Result<Fenced<()>, PortError>;

    /// Clears the provider's pause. Failed pieces stay failed.
    async fn provider_recovered(
        &self,
        fence: &Fence,
        generation: &str,
    ) -> Result<Fenced<()>, PortError>;
}
