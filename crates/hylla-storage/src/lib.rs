//! The Storage port: the one trait the embedded adapter
//! (`hylla-storage-sqlite`) implements. Kept a trait, not a concrete type, so
//! the planned storage seam stays a real dependency-inversion boundary.
//!
//! This crate exists to collapse the Go MVP's five uncoordinated write methods
//! into one atomic [`Storage::apply`], replace its silent `first:100` reads
//! with cursor-drained-by-default streams plus an explicit-limit paged form,
//! and give every adapter one typed [`StorageError`] instead of
//! substring-matching driver error text. This crate defines the port only —
//! no adapter lives here, and no behavioral mock of it should either; the
//! reusable contract test suite that proves an adapter honors this trait
//! lives in `hylla-test-support`.

pub mod blob;
pub mod board_format;
pub mod error;
pub mod lean_write;
pub mod traits;
mod work_embedding_job;

pub use work_embedding_job::{
    WorkEmbeddingAcceptedBatch, WorkEmbeddingCoverageKey, WorkEmbeddingDeclarationId,
    WorkEmbeddingDeclarationIdError, WorkEmbeddingJob, WorkEmbeddingJobError,
    WorkEmbeddingJobFence, WorkEmbeddingJobLease, WorkEmbeddingJobResult, WorkEmbeddingJobState,
    WorkEmbeddingResultState, validate_work_embedding_now, validate_work_embedding_uuid,
};

pub use blob::BlobStore;
pub use board_format::{BoardFormat, WORK_FORMAT_COMPACT, WORK_FORMAT_LEAN};
pub use error::{
    CasDriftCause, ClobberRemedy, IngestDigestError, REMEDY_MARKER, StorageError, WindowBound,
    WorkingAdvanceConflict, WorkingEdgeConflict,
};
/// Re-exported beside [`EmbeddingWrite`], whose target identity it completes.
pub use hylla_model::EmbeddingFacet;
pub use lean_write::{
    LeanBoardWrite, LeanBoardWritten, LeanChange, LeanChangeField, LeanOp, LeanPlace, LeanTrace,
    lean_link_trace_id,
};
pub use traits::{
    AbandonReport, Activation, ArtifactMeta, CasExpectation, CasIntent, ConceptRefineWrite,
    DoiBinding, EdgeLabelCount, EmbeddingApplyReport, EmbeddingOutcome, EmbeddingWrite,
    ExternalFact, GraphEdgeRow, GraphHead, GraphNodeRow, INGEST_RECEIPT_PAYLOAD_VERSION,
    IngestCandidateApply, IngestCandidateOutcome, IngestCheckpoint, IngestCheckpointState,
    IngestDigest, IngestFinalize, IngestFinalizeOutcome, KeywordTerm, NodeKindCount, NodeLabelRow,
    OpenVector, PromoteReport, PromoteWorking, ReconcileReport, RetainedSummaryInvalidation,
    RetireAnchor, RowWindowTimes, SnapshotTime, SnapshotVersion, Storage, VectorIndex,
    VeracityAnchor, VersionedRowKind, WorkAddressedRoute, WorkCardFacts, WorkCardOrder,
    WorkCardPlace, WorkCardSelection, WorkChange, WorkChanges, WorkEntryHit, WorkEntryWalk,
    WorkReceiptProjectionState, WorkReceiptRoute, WorkReceiptRow, WorkReceiptStage,
    WorkReceiptStamp, WorkReceiptStamped, WorkingAdvance, WorkingAdvanceReport, WorkingBandState,
    WorkingClose, WorkingEdgeClose, WorkingEdgeOpen, WorkingOpen, WorkingSetOp,
    WorkingSetOpIdentity, edge_content_fingerprint,
};
