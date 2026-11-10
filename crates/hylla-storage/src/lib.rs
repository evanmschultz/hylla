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

pub mod blob;
pub mod error;
pub mod placement;
pub mod traits;
pub use placement::{
    CandidatePlacementEffect, CandidatePlacementTarget, PlacementCoordinates, StoredPlacement,
};
mod work_embedding_job;
mod work_metadata;
pub use work_metadata::{
    WorkCurrentMetadata, WorkNoticeMetadata, WorkNoticeMutation, WorkReceiptMetadata,
    WorkReceiptMetadataWrite, WorkReceiptStage,
};

pub use work_embedding_job::{
    WorkEmbeddingAcceptedBatch, WorkEmbeddingCoverageKey, WorkEmbeddingDeclarationId,
    WorkEmbeddingDeclarationIdError, WorkEmbeddingJob, WorkEmbeddingJobError,
    WorkEmbeddingJobFence, WorkEmbeddingJobLease, WorkEmbeddingJobResult, WorkEmbeddingJobState,
    WorkEmbeddingResultState, validate_work_embedding_now, validate_work_embedding_uuid,
};

pub use blob::BlobStore;
pub use error::{
    CasDriftCause, ClobberRemedy, IngestDigestError, REMEDY_MARKER, StorageError, WindowBound,
    WorkingAdvanceConflict, WorkingEdgeConflict,
};
/// Re-exported beside [`EmbeddingWrite`], whose target identity it completes.
pub use hylla_model::EmbeddingFacet;
pub use traits::{
    AbandonReport, Activation, ArtifactMeta, CandidateGenerationGuard, CasExpectation, CasIntent,
    ConceptRefineWrite, DoiBinding, EmbeddingApplyReport, EmbeddingOutcome, EmbeddingWrite,
    ExternalFact, GraphHead, INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply,
    IngestCandidateOutcome, IngestCheckpoint, IngestCheckpointState, IngestDigest, IngestFinalize,
    IngestFinalizeOutcome, PromoteReport, PromoteWorking, ReconcileReport, RetainedCandidateNode,
    RetainedSummaryInvalidation, RetireAnchor, RowWindowTimes, SnapshotTime, SnapshotVersion,
    Storage, SummaryChildAnchor, SummaryContentAnchor, SummarySnapshotSource, VectorIndex,
    VeracityAnchor, VersionedRowKind, WorkAddressedRoute, WorkBoardHeader, WorkBoardHeaderCapture,
    WorkBoardHeaderFeed, WorkCardFacts, WorkCardPlace, WorkCardSelection,
    WorkReceiptProjectionState, WorkReceiptRoute, WorkingAdvance, WorkingAdvanceReport,
    WorkingBandState, WorkingClose, WorkingEdgeClose, WorkingEdgeOpen, WorkingOpen, WorkingSetOp,
    WorkingSetOpIdentity, edge_content_fingerprint,
};
