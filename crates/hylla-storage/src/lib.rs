//! The Storage port: the one trait the embedded adapter
//! (`hylla-storage-sqlite`) implements. Kept a trait, not a concrete type, so
//! the SPEC-planned storage seam stays a real dependency-inversion boundary.
//!
//! This crate exists to collapse the Go MVP's five uncoordinated write methods
//! into one atomic [`Storage::apply`], replace its silent `first:100` reads
//! with cursor-drained-by-default streams plus an explicit-limit paged form,
//! and give every adapter one typed [`StorageError`] instead of
//! substring-matching driver error text. This crate defines the port only —
//! no adapter lives here, and no behavioral mock of it should either; the
//! reusable contract test suite that proves an adapter honors this trait
//! lives in `hylla-test-support`.

#[derive(Debug, thiserror::Error)]
#[error("the logical read was cancelled")]
pub struct ReadCancelled;

/// Cancellation for one logical read, including all of its cursor chunks.
#[derive(Clone, Debug)]
pub struct ReadContext(tokio::sync::watch::Sender<bool>);

impl Default for ReadContext {
    fn default() -> Self {
        Self(tokio::sync::watch::channel(false).0)
    }
}

impl ReadContext {
    pub fn cancel(&self) {
        self.0.send_replace(true);
    }

    pub fn is_cancelled(&self) -> bool {
        *self.0.borrow()
    }

    pub fn cancellation_signal(&self) -> tokio::sync::watch::Sender<bool> {
        self.0.clone()
    }

    pub fn check(&self) -> Result<(), StorageError> {
        if self.is_cancelled() {
            Err(StorageError::Backend(Box::new(ReadCancelled)))
        } else {
            Ok(())
        }
    }
}

pub mod blob;
pub mod error;
pub mod stats;
pub mod traits;
pub use stats::GraphStats;

/// Payload-free HEAD node fields for whole-response graph consumers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayNode {
    pub id: hylla_model::NodeId,
    pub name: String,
    pub kind: String,
    pub enriched: bool,
    pub has_children: bool,
}

/// Payload-free edge fields; endpoint membership is not a selection predicate.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayEdge {
    pub from: hylla_model::NodeId,
    pub to: hylla_model::NodeId,
    pub edge_family: hylla_model::EdgeFamily,
    pub relation_kind: Option<String>,
}

/// Explicit HEAD display selection; exclusions take precedence over inclusions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplayQuery {
    pub scope: hylla_model::Scope,
    pub include_kinds: Vec<String>,
    pub exclude_kinds: Vec<String>,
}

/// Raw and excluded node counts grouped in storage, without identity transfer.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DisplayNodeCounts {
    pub raw: u64,
    pub excluded_by_kind: std::collections::BTreeMap<String, u64>,
}

/// Why a retained legacy edge cannot be drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisplayEdgeClass {
    Drawn,
    Filtered,
    Unresolved,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassifiedDisplayEdge {
    pub edge: DisplayEdge,
    pub class: DisplayEdgeClass,
}

pub use blob::BlobStore;
pub use error::{
    CasDriftCause, ClobberRemedy, IngestDigestError, REMEDY_MARKER, StorageError, WindowBound,
    WorkingAdvanceConflict, WorkingEdgeConflict,
};
/// Re-exported beside [`EmbeddingWrite`], whose target identity it completes.
pub use hylla_model::EmbeddingFacet;
pub use traits::{
    AbandonReport, Activation, ArtifactMeta, CasExpectation, CasIntent, ConceptRefineWrite,
    DoiBinding, EmbeddingApplyReport, EmbeddingOutcome, EmbeddingWrite, ExternalFact, GraphHead,
    INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestCandidateOutcome, IngestCheckpoint,
    IngestCheckpointState, IngestDigest, IngestFinalize, IngestFinalizeOutcome, NodeCounts,
    PromoteReport, PromoteWorking, ReconcileReport, RetireAnchor, RowWindowTimes, SnapshotTime,
    SnapshotVersion, Storage, VectorIndex, VeracityAnchor, VersionedRowKind, WorkAddressedRoute,
    WorkCardFacts, WorkReceiptProjectionState, WorkReceiptRoute, WorkingAdvance,
    WorkingAdvanceReport, WorkingBandState, WorkingClose, WorkingEdgeClose, WorkingEdgeOpen,
    WorkingOpen, WorkingSetOp, WorkingSetOpIdentity, edge_content_fingerprint,
};
