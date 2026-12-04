//! `StorageError` — the one typed error enum every `Storage`/`BlobStore`
//! adapter returns.
//!
//! The Go MVP's storage adapter leaned on substring-matching driver error
//! text to distinguish "not found" from "backend broke". Every adapter-observable outcome this crate's callers
//! need to branch on gets its own variant here instead: a missing artifact is
//! never a zero-value `ArtifactMeta`, it is `StorageError::ArtifactNotFound`.
//! Adapter-internal failures that callers cannot meaningfully branch on
//! (a SQLite I/O error, an FTS index failure) are wrapped opaquely in
//! [`StorageError::Backend`] rather than each adapter inventing its own
//! error type that this crate would then have to know about.

use hylla_model::{ArtifactRef, EdgeFamily, NodeId, Scope};
use thiserror::Error;

use crate::traits::{IngestCheckpointState, IngestDigest};

/// The pasteable `hylla` invocation that clears a wedged artifact's retained
/// ingest checkpoint.
///
/// ONE source for a string TWO crates render: this refusal exists in both the
/// port and the adapter, and a remedy that names an unrunnable door is worse
/// than none — so the door's spelling is a function call, never a literal a
/// second variant can drift from. Flag names track
/// `hylla ingest abandon`; renaming either without the other is the defect this
/// closes.
///
/// Both key fields are ingest INPUT, so the operator's paste is an execution
/// surface: each renders POSIX-quoted, one argv element per value, metacharacters
/// inert. Control bytes admit no quoting at all — a pty consumes them as it
/// receives them — so a key holding one renders NO command rather than a
/// command that runs something else. The refusal itself is a paste too, so it
/// carries an unbalanced quote: a shell fed a lexically incomplete line waits
/// for the close and executes nothing, whereas prose whose first word is a bare
/// token is a command line the shell will happily try to run.
#[must_use]
pub fn abandon_ingest_remedy(artifact: &ArtifactRef, candidate: i64) -> String {
    let pasteable = |value: &str| {
        if value.bytes().any(|b| b < 0x20 || b == 0x7f) {
            return None;
        }
        shlex::try_quote(value).ok().map(|q| q.into_owned())
    };
    match (
        pasteable(&artifact.artifact_id),
        pasteable(&artifact.branch),
    ) {
        (Some(artifact_id), Some(branch)) => format!(
            "hylla ingest abandon --artifact-id {artifact_id} --branch {branch} \
             --candidate {candidate}"
        ),
        _ => "none: this artifact key's control bytes admit no shell quoting, so no command \
              can be rendered"
            .to_owned(),
    }
}

/// Opens the remedy clause that closes a working-clobber refusal's detail.
///
/// ONE definition in the PORT, because three layers read it: the adapter
/// renders it into the detail, the double must render the same vocabulary to
/// stay a faithful mirror, and [`CasDriftCause::remedy_clause`] renders the
/// same clause from the typed remedy for a boundary that must not carry the
/// detail itself.
///
/// What follows the marker is closed-enum fixed prose ([`ClobberRemedy`]) —
/// never a node id, never a content fingerprint — which is what makes the
/// clause safe to hand an agent whose scope gate forbids the detail.
pub const REMEDY_MARKER: &str = "To proceed:";

/// Which window bound a refusal's offending snapshot came from.
///
/// ONE definition in the PORT, for the same reason [`ClobberRemedy`] is one:
/// the label names a SCHEMA COLUMN its reader will go and query, and three
/// layers handle it — the adapter renders it, the in-process double must render
/// the same vocabulary to stay a faithful mirror, and the shared contract suite
/// asserts it against BOTH. Two hand-written spellings agree only until one is
/// edited, and a refusal naming the bound that did NOT collide sends its reader
/// to a row that is fine.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowBound {
    /// The `snapshot_start` column — where the window opens.
    Start,
    /// The `snapshot_end` column — where the window closes. `None` is an open
    /// HEAD row, so a stamped end reaching a refusal came from a caller payload
    /// rather than from a row the adapter read.
    End,
}

impl WindowBound {
    /// The vocabulary a reader RANGES over instead of re-listing it. Extending
    /// this list is a REVIEW obligation, since stable Rust cannot see an
    /// omission. What a new variant DOES force is a written column: the
    /// pinned-vocabulary test matches on the enum with no wildcard, so the arm
    /// must be authored even when this list never reaches it.
    pub const ALL: [Self; 2] = [Self::Start, Self::End];
}

impl std::fmt::Display for WindowBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Start => "version_start",
            Self::End => "version_end",
        })
    }
}

/// What the refused writer can actually do next — supplied BY the caller,
/// because only the call site knows whose write was stopped, and each of them
/// holds different authority over the live GDD session. Typed, so a remedy the
/// receiving operator has no power to carry out is unrepresentable; a free-form
/// string would let any call site render any sentence.
///
/// Port-owned: [`StorageError::CasDrift`]'s `detail` carries this text on a
/// documented route, so it is part of what an adapter must reproduce, not an
/// adapter's private wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClobberRemedy {
    /// Ingest-facing committed writes. The operator driving the ingest owns the
    /// session, so they alone can decide between keeping and discarding the
    /// in-flight work — Hylla will not clear the residue on their behalf.
    Ingest,
    /// The live GDD session's own graph leg. Its identity moved into the
    /// working band under it, so resolving "the session" is self-referential:
    /// what it can do is write through the band that owns the row.
    GddSession,
    /// An enrichment agent submitting a summary. It holds no session authority
    /// and cannot ingest; its grounding anchors are stale the moment an overlay
    /// lands, so the only sound retry is a fresh context.
    EnrichmentSubmit,
    /// An agent submitting a concept body. It holds no session authority, cannot
    /// ingest, and asked for no enrichment context to re-request — its identity
    /// simply moved under it, so waiting out the session is its only move.
    ConceptSubmit,
}

impl ClobberRemedy {
    /// The vocabulary a reader RANGES over instead of re-listing it — a second
    /// hand-written list drifts the moment an arm is added.
    ///
    /// What the neighbouring `const` block locks at COMPILE time is POSITION
    /// AGREEMENT against the deliberately private `slot` mapping — a position
    /// index is an implementation detail no caller may depend on, so it stays
    /// unlinkable from public docs: an entry whose slot does not address its
    /// own index fails the build. That is the whole of the machine check.
    /// Extending this list when a variant is added is a REVIEW obligation —
    /// stable Rust cannot see the omission, and an arm missing from here is
    /// reached by no test that ranges over it.
    pub const ALL: [Self; 4] = [
        Self::Ingest,
        Self::GddSession,
        Self::EnrichmentSubmit,
        Self::ConceptSubmit,
    ];

    /// This variant's position in [`Self::ALL`].
    const fn slot(self) -> usize {
        match self {
            Self::Ingest => 0,
            Self::GddSession => 1,
            Self::EnrichmentSubmit => 2,
            Self::ConceptSubmit => 3,
        }
    }
}

const _: () = {
    let mut i = 0;
    while i < ClobberRemedy::ALL.len() {
        assert!(
            ClobberRemedy::ALL[i].slot() == i,
            "ClobberRemedy::ALL and ClobberRemedy::slot disagree on a position"
        );
        i += 1;
    }
};

impl std::fmt::Display for ClobberRemedy {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Ingest => f.write_str("commit the GDD session, or abandon it, then re-ingest"),
            Self::GddSession => f.write_str(
                "edit this identity through the session's working overlay (advance_working), or \
                 promote the session before writing it in the committed band",
            ),
            Self::EnrichmentSubmit => f.write_str(
                "re-request enrichment context once the GDD session has promoted, then resubmit \
                 against the fresh anchors",
            ),
            Self::ConceptSubmit => f.write_str(
                "resubmit this concept once the GDD session on the artifact has promoted or been \
                 abandoned",
            ),
        }
    }
}

/// Why a [`StorageError::CasDrift`] refused its write.
///
/// One variant, many causes: the refusals share zero-write semantics, but a
/// caller — and a user-declared workflow routing on the outcome — must tell
/// them apart without reading prose. Each cause answers "what would change the
/// outcome": a fresh read, a different request, the GDD session resolving, or
/// nothing short of repairing stored state.
///
/// A new cause breaks only exhaustive matches; `WorkError::is_raw_cas_race` reads it as a fault.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CasDriftCause {
    /// Live state read inside the write transaction no longer matches what the
    /// caller anchored (version, region/content hash, prior enrichment, alias
    /// inventory, containment frontier, a row appearing where absence was
    /// expected). A fresh read and a rebuilt request may land.
    AnchorDrift,
    /// The anchored identity has no open row: evicted, or never written. A
    /// fresh read shows whether it came back.
    TargetAbsent,
    /// The request itself breaks its intent's contract. Resubmitting it
    /// unchanged fails identically, whatever the live state.
    MalformedIntent,
    /// A committed write would close a LIVE GDD working row into the committed
    /// band. Stays refused until the session promotes or is abandoned.
    WorkingBandClobber {
        /// What the refused writer can do next.
        remedy: ClobberRemedy,
    },
    /// A grounding frontier carries a live GDD working `contains` edge, so no
    /// committed grounding claim can be made about it yet.
    FrontierMidEdit {
        /// What the refused writer can do next.
        remedy: ClobberRemedy,
    },
    /// A working-band row the request writes is not one a GDD session owns:
    /// corpus scope, a band other than the session band, a caller-stamped
    /// working close, or a working mint sharing its batch with head-advancing
    /// committed rows.
    WorkingBandAuthority,
    /// An incoming window overlaps an already-closed window of the same
    /// identity; two windows covering one snapshot would break every temporal
    /// read.
    WindowOverlap,
    /// Stored rows violate a storage invariant (duplicate open rows, an
    /// embedding bounded by no or several node windows, a corrupt close). No
    /// retry fixes it.
    CorruptHistory,
    /// A forward write lands at or below a snapshot its scope already
    /// recorded, so a read pinned there would change after the fact. The same
    /// request placed above the scope's high-water mark may land.
    StaleSnapshot,
}

impl CasDriftCause {
    /// Every cause, remedy-bearing ones at one representative remedy — the
    /// vocabulary a test ranges over instead of re-listing it.
    pub const ALL: [Self; 9] = [
        Self::AnchorDrift,
        Self::TargetAbsent,
        Self::MalformedIntent,
        Self::WorkingBandClobber {
            remedy: ClobberRemedy::Ingest,
        },
        Self::FrontierMidEdit {
            remedy: ClobberRemedy::EnrichmentSubmit,
        },
        Self::WorkingBandAuthority,
        Self::WindowOverlap,
        Self::CorruptHistory,
        Self::StaleSnapshot,
    ];

    /// The caller-supplied next step, for the causes that carry one.
    #[must_use]
    pub const fn remedy(self) -> Option<ClobberRemedy> {
        match self {
            Self::WorkingBandClobber { remedy } | Self::FrontierMidEdit { remedy } => Some(remedy),
            Self::AnchorDrift
            | Self::TargetAbsent
            | Self::MalformedIntent
            | Self::WorkingBandAuthority
            | Self::WindowOverlap
            | Self::CorruptHistory
            | Self::StaleSnapshot => None,
        }
    }

    /// The remedy rendered as the [`REMEDY_MARKER`]-led clause an agent-facing
    /// boundary may carry: fixed prose only, never a node id or fingerprint.
    #[must_use]
    pub fn remedy_clause(self) -> Option<String> {
        self.remedy()
            .map(|remedy| format!("{REMEDY_MARKER} {remedy}."))
    }
}

impl std::fmt::Display for CasDriftCause {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::AnchorDrift => "anchor-drift",
            Self::TargetAbsent => "target-absent",
            Self::MalformedIntent => "malformed-intent",
            Self::WorkingBandClobber { .. } => "working-band-clobber",
            Self::FrontierMidEdit { .. } => "frontier-mid-edit",
            Self::WorkingBandAuthority => "working-band-authority",
            Self::WindowOverlap => "window-overlap",
            Self::CorruptHistory => "corrupt-history",
            Self::StaleSnapshot => "stale-snapshot",
        })
    }
}

/// Construction error for an [`IngestDigest`].
///
/// The checkpoint schema stores digests as canonical lowercase SHA-256 hex.
/// Rejecting every other spelling at the type boundary makes equality
/// byte-stable across adapters and prevents uppercase/short aliases for the
/// same logical digest.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum IngestDigestError {
    /// The supplied token was not exactly 64 lowercase hexadecimal characters.
    #[error("ingest digest must be exactly 64 lowercase hexadecimal characters: {value:?}")]
    Invalid {
        /// The rejected token, retained for a caller-facing validation error.
        value: String,
    },
}

/// Errors returned by any [`crate::traits::Storage`] or
/// [`crate::blob::BlobStore`] implementation.
///
/// Callers branch on the variant (never on `Display` text) — e.g.
/// `Storage::get_artifact` returning `Err(StorageError::ArtifactNotFound(_))`
/// is how "no such artifact" is distinguished from every other failure mode,
/// replacing the Go MVP's ambiguous zero-value-vs-error return shape.
#[derive(Debug, Error)]
pub enum StorageError {
    /// Durable Work job ownership was refused.
    #[error(transparent)]
    WorkEmbeddingJob(#[from] crate::WorkEmbeddingJobError),

    /// The adapter cannot durably coalesce Work embedding jobs.
    #[error("work embedding job admission is not supported by this storage adapter")]
    WorkEmbeddingJobUnsupported,

    /// Work-only schema initialization has not completed on this handle.
    #[error("work embedding job admission requires Work schema initialization")]
    WorkEmbeddingJobSchemaRequired,

    /// The adapter cannot gate embedding publication at its write lock.
    #[error("deadline-gated embedding publication is not supported by this storage adapter")]
    EmbeddingDeadlineUnsupported,

    /// A compact Work read cannot decode the stored node content.
    #[error("work node {id} has corrupt content: {reason}")]
    WorkNodeCorrupt {
        /// The stored node identity.
        id: NodeId,
        /// The failed content invariant.
        reason: String,
    },

    /// The adapter cannot atomically maintain validated Work receipt routes.
    #[error("validated work receipt projection is not supported by this storage adapter")]
    WorkReceiptProjectionUnsupported,

    /// `get_artifact`/`delete_artifact` was asked for a key with no row —
    /// never a silently-returned zero-value `ArtifactMeta`.
    #[error("artifact not found: {0}")]
    ArtifactNotFound(ArtifactRef),

    /// The adapter does not implement the durable ingest-checkpoint protocol.
    ///
    /// Every checkpoint/epoch port method defaults to this fail-loud error. An
    /// adapter must opt in to the complete inspect/epoch/apply/finalize
    /// contract; silently treating the checkpoint as absent or fabricating an
    /// epoch would reintroduce the races the protocol exists to close.
    #[error("durable ingest checkpoints are not supported by this storage adapter")]
    IngestCheckpointUnsupported,

    /// Candidate application/finalization observed a different artifact head
    /// from the exact base recorded by the ingest attempt.
    #[error("ingest head drift for {artifact}: expected {expected:?}, observed {actual:?}")]
    IngestHeadDrift {
        /// Artifact+branch whose head drifted.
        artifact: ArtifactRef,
        /// Expected packed committed snapshot, or `None` for an absent row.
        expected: Option<i64>,
        /// Observed packed committed snapshot, or `None` for an absent row.
        actual: Option<i64>,
    },

    /// Candidate application observed that artifact-scoped state changed after
    /// the pipeline pinned its planning epoch.
    #[error(
        "ingest mutation-epoch drift for {artifact}: expected epoch {expected}, observed {actual}"
    )]
    IngestMutationEpochDrift {
        /// Artifact+branch whose mutation epoch drifted.
        artifact: ArtifactRef,
        /// Epoch pinned before filesystem walking and candidate planning.
        expected: u64,
        /// Epoch observed inside the serialized candidate transaction.
        actual: u64,
    },

    /// Candidate application found committed graph/vector state newer than the
    /// exact published artifact head it planned from.
    #[error(
        "ingest unpublished-state drift for {artifact}: published head {expected_head:?}, \
         observed maximum committed state {actual_max}"
    )]
    IngestUnpublishedStateDrift {
        /// Artifact+branch carrying unpublished committed state.
        artifact: ArtifactRef,
        /// Exact published artifact head expected by the candidate.
        expected_head: Option<i64>,
        /// Maximum committed graph/vector/mapping snapshot observed in-transaction.
        actual_max: i64,
    },

    /// An ordinary artifact mutation was attempted while an ingest candidate
    /// owns the artifact's retained `Applied` checkpoint.
    #[error(
        "artifact mutation {operation} blocked for {artifact}: ingest candidate \
         {active_candidate} is applied but not finalized"
    )]
    ArtifactMutationBlockedByIngest {
        /// Artifact+branch protected by the active checkpoint.
        artifact: ArtifactRef,
        /// Packed committed candidate owned by the checkpoint.
        active_candidate: i64,
        /// Stable mutation-door name for diagnostics.
        operation: String,
    },

    /// An artifact-scoped mutation could not advance its durable epoch without
    /// overflowing the port's `u64` domain.
    #[error("artifact mutation epoch overflow for {artifact}: current epoch {current}")]
    ArtifactMutationEpochOverflow {
        /// Artifact+branch whose counter is exhausted.
        artifact: ArtifactRef,
        /// Current maximum epoch which could not be advanced.
        current: u64,
    },

    /// A different candidate already owns the artifact's retained checkpoint.
    #[error(
        "ingest already in progress for {artifact}: active candidate {active_candidate}, \
         requested candidate {requested_candidate}"
    )]
    IngestInProgress {
        /// Artifact+branch carrying the active checkpoint.
        artifact: ArtifactRef,
        /// Packed committed snapshot held by the active checkpoint.
        active_candidate: i64,
        /// Packed committed snapshot requested by the losing caller.
        requested_candidate: i64,
    },

    /// The same artifact/candidate was offered with a different logical digest
    /// or exact publication-mapping intent.
    ///
    /// A publication-intent mismatch uses this typed conflict even when the
    /// caller reused the retained digest, because replay authority is the pair
    /// `(request_digest, publication_mapping)`, never the digest alone.
    #[error(
        "ingest intent conflict for {artifact} at candidate {candidate}: \
         checkpoint {expected_digest}, caller {actual_digest}"
    )]
    IngestDigestConflict {
        /// Artifact+branch carrying the checkpoint.
        artifact: ArtifactRef,
        /// Packed committed candidate snapshot.
        candidate: i64,
        /// Logical request digest retained by the checkpoint.
        expected_digest: IngestDigest,
        /// Logical request digest supplied by the caller.
        actual_digest: IngestDigest,
    },

    /// A checkpoint operation was attempted from the wrong durable state.
    #[error(
        "ingest checkpoint state conflict for {artifact} at candidate {candidate}: \
         expected {expected}, observed {actual}"
    )]
    IngestStateConflict {
        /// Artifact+branch carrying the checkpoint.
        artifact: ArtifactRef,
        /// Packed committed candidate snapshot.
        candidate: i64,
        /// State required by the attempted transition.
        expected: IngestCheckpointState,
        /// State actually retained by storage.
        actual: IngestCheckpointState,
    },

    /// The operator escape was asked to abandon a candidate, but the artifact
    /// retains no checkpoint at all.
    ///
    /// A refusal, not a success: reporting `Ok` here would let a mistyped
    /// artifact/branch look like a completed rescue while the genuinely wedged
    /// artifact stayed wedged.
    #[error(
        "nothing to abandon for {artifact}: no retained ingest checkpoint at requested \
         candidate {requested_candidate}"
    )]
    IngestNothingToAbandon {
        /// Artifact+branch the caller believed was wedged.
        artifact: ArtifactRef,
        /// Packed committed candidate the caller asked to destroy.
        requested_candidate: i64,
    },

    /// The artifact holds GDD working rows inside the candidate-application
    /// transaction: an edit session is open. The candidate writes nothing and
    /// the rows are left exactly as found.
    #[error(
        "ingest working-state drift for {artifact}: {rows} working rows in band {band} at candidate apply"
    )]
    IngestWorkingStateDrift {
        /// Artifact+branch carrying unexpected working rows.
        artifact: ArtifactRef,
        /// Exact working-row count observed inside the transaction.
        rows: u64,
        /// Committed band the working rows scale within.
        band: i64,
    },

    /// A retained checkpoint row violates the port's hydration invariants.
    #[error("corrupt ingest checkpoint for {artifact}: {detail}")]
    IngestCheckpointCorrupt {
        /// Artifact+branch whose row could not be hydrated.
        artifact: ArtifactRef,
        /// Precise invariant failure; callers branch on the variant.
        detail: String,
    },

    /// The ingest layer does not understand the checkpoint receipt encoding.
    ///
    /// A hard failure is a contract with the operator, so the rendered message
    /// carries everything recovery needs: which artifact is stuck, both
    /// versions, and a PASTEABLE `hylla` invocation. A remedy naming a Rust
    /// trait method is no door at all — recovery runs THROUGH the product's own
    /// command surface, never through hand-written SQL against the corpus.
    #[error(
        "unsupported ingest checkpoint payload version for {artifact} at candidate {candidate}: \
         found {found}, this build reads {expected}; remedy: {}",
        abandon_ingest_remedy(artifact, *candidate)
    )]
    IngestPayloadVersionUnsupported {
        /// Artifact+branch whose checkpoint cannot be read.
        artifact: ArtifactRef,
        /// Packed candidate snapshot naming the retained row.
        candidate: i64,
        /// Version stored in or supplied to the checkpoint.
        found: u32,
        /// Version this build encodes and decodes.
        expected: u32,
    },

    /// `get_node` was asked for an id with no row in the given scope.
    #[error("node not found in scope {scope:?}: {id}")]
    NodeNotFound {
        /// The scope the lookup was restricted to.
        scope: Scope,
        /// The id that had no matching row.
        id: NodeId,
    },

    /// A blob lookup (`BlobStore::get`/`has`) found no content under `hash`.
    #[error("blob not found: {hash}")]
    BlobNotFound {
        /// The content hash that had no matching blob.
        hash: String,
    },

    /// `apply(ChangeSet)` was given a batch that failed its own
    /// pre-write validation — per the all-or-nothing contract, this means
    /// zero writes happened for the whole batch.
    #[error("changeset failed validation, no writes performed: {0}")]
    Validation(#[from] hylla_model::ChangeSetError),

    /// A guarded or invariant-checked write was refused with zero writes: the
    /// `apply_cas` compare-and-set predicate failed (concurrent mutation,
    /// eviction, ABA caught by `snapshot_start`), or a write — CAS or plain —
    /// would break a window, working-band or stored-history invariant. Never a
    /// silent no-op that would leave a landed file edit orphaned from its
    /// graph projection.
    #[error("CAS refusal on node {id} ({cause}): {detail}")]
    CasDrift {
        /// The node (or edge `from`) the refusal names.
        id: NodeId,
        /// Why the write was refused — the field callers branch on.
        cause: CasDriftCause,
        /// Human diagnostics only; never parsed.
        detail: String,
    },

    /// An embedding outcome carried a non-finite IEEE-754 component. Vector
    /// indexes require finite coordinates, so the whole batch is rejected
    /// before any storage transaction or write.
    #[error(
        "embedding for node {node_id} has a non-finite component at index {index} \
         (bits {bits:#010x})"
    )]
    EmbeddingNonFinite {
        /// Node whose embedding contained the invalid component.
        node_id: NodeId,
        /// Zero-based component index of the first non-finite value.
        index: usize,
        /// Exact raw IEEE-754 bits, preserving NaN payload/sign and infinity sign.
        bits: u32,
    },

    /// A plain [`crate::traits::Storage::apply`] batch (the GENERAL write unit)
    /// carried TWO+ rows for ONE node/edge identity. The
    /// adapter's ordered `ON CONFLICT (… snapshot_start) DO UPDATE` upsert would
    /// resolve them as a silent in-place clobber, whose OUTCOME depends on
    /// batch order — a
    /// `[V@c2 open, V[c2,c3) closed]` pair lands the identity with NO open row
    /// yet slips the per-row eviction re-add filter, stranding a dangling open
    /// incident edge (runtime-proven PROBE-D). A duplicate identity in one batch
    /// is therefore ALWAYS a deterministic caller bug, rejected LOUD with ZERO
    /// writes so per-identity outcome stays well-defined (one row per identity).
    /// Distinct from [`Self::CasDrift`] (which the `apply_cas` gate raises for the
    /// same shape) so a plain-apply caller branches on a non-CAS variant. Callers
    /// branch on the VARIANT, never on `detail`.
    #[error("apply batch has a duplicate identity, no writes performed: {id} ({detail})")]
    DuplicateBatchIdentity {
        /// The first duplicated node/edge identity (edge names its `from`).
        id: NodeId,
        /// Which identity duplicated, for diagnostics only.
        detail: String,
    },

    /// `record_snapshot_version` was asked to record a mapping for an
    /// `(artifact_id, branch, snapshot)` key that already has a row (F4
    /// ruling). The snapshot↔version mapping is WRITE-ONCE: a
    /// re-record is a caller bug (double-ingest / double-commit at one
    /// snapshot), surfaced LOUD with zero overwrite so a wrong version/hash can
    /// never silently replace the durable mapping a time-travel deps query
    /// depends on. Callers branch on the VARIANT, never the text.
    #[error("snapshot-version mapping already recorded for {artifact} at snapshot {snapshot}")]
    SnapshotVersionConflict {
        /// The artifact key whose mapping already exists.
        artifact: ArtifactRef,
        /// The snapshot value (packed `i64`) that already carries a row.
        snapshot: i64,
    },

    /// `record_snapshot_version` or mapping hydration observed a snapshot that
    /// is not committed: negative values and actual GDD working-band values
    /// cannot name durable snapshot↔release identity. Legacy nonnegative raw
    /// band-0 values remain accepted for compatibility.
    #[error(
        "snapshot-version mapping for {artifact} requires a committed snapshot, got {snapshot}"
    )]
    SnapshotVersionNotCommitted {
        /// The artifact key whose mapping was rejected or could not hydrate.
        artifact: ArtifactRef,
        /// The rejected packed/raw snapshot value.
        snapshot: i64,
    },

    /// A `git_hash` already recorded at a committed snapshot was re-offered for
    /// a DIFFERENT snapshot — the hash->ordinal mapping is INJECTIVE (write-once
    /// per hash). The trigger class: a net-no-op GDD session
    /// (edit-then-revert) whose git leg REUSED HEAD's already-mapped hash;
    /// promoting it would map ONE git commit to TWO committed ordinals, silently
    /// masking git-hash temporal resolution (`as_of git_hash` first-match). LOUD,
    /// zero-write reject BEFORE the mapping INSERT — the storage boundary owns
    /// this invariant for EVERY caller, distinct from the orphan-RETRY path whose
    /// reused hash is NOT yet mapped. Callers branch on the VARIANT, never text.
    #[error(
        "git hash {git_hash} already maps to committed snapshot {existing_snapshot} for {artifact} \
         (hash->ordinal mapping is injective / write-once)"
    )]
    DuplicateGitHash {
        /// The artifact key whose mapping already carries this hash.
        artifact: ArtifactRef,
        /// The commit hash that is already recorded.
        git_hash: String,
        /// The committed snapshot (packed `i64`) that hash already maps to.
        existing_snapshot: i64,
    },

    /// `snapshot_versions` carried a row with a NON-NULL `version` but a NULL
    /// `scheme` (F8): a STALE row written before the scheme discriminator
    /// existed, whose release encoding is now unknowable. Hydration fails LOUD
    /// naming re-ingest rather than silently defaulting the scheme (which would
    /// mis-order a git ordinal against packed semver) — a value without its
    /// scheme is uninterpretable, not a benign missing column.
    #[error(
        "snapshot-version row for {artifact} at snapshot {snapshot} has a version but no scheme \
         (pre-discriminator row) — re-ingest the artifact to restamp it"
    )]
    SnapshotVersionSchemeMissing {
        /// The artifact key whose stale row was read.
        artifact: ArtifactRef,
        /// The snapshot value (packed `i64`) of the stale row.
        snapshot: i64,
    },

    /// [`crate::traits::Storage::advance_working`]'s compare-and-set did not
    /// hold (F5 substrate): the open row the GDD working-band edit
    /// targeted drifted its working snapshot or its `region_hash`, or was
    /// evicted / duplicated / lost its locator between the caller's read and
    /// the advance. A LOUD, zero-write reject carrying a typed
    /// [`WorkingAdvanceConflict`] discriminant — callers branch on the
    /// discriminant, NEVER on `Display` text — never the silent 0-row no-op an
    /// in-place `UPDATE ... WHERE snapshot_start = ?` would otherwise become.
    #[error("working-advance conflict on node {id}: {conflict}")]
    WorkingAdvance {
        /// The node whose open row failed the compare-and-set.
        id: NodeId,
        /// Which invariant the open row violated (typed, branchable).
        conflict: WorkingAdvanceConflict,
    },

    /// [`crate::traits::Storage::advance_working_set`]'s EDGE working-band CAS
    /// did not hold (D3s-1a): the `(from, to, edge_family, relation_kind)` edge
    /// identity an `EdgeOpen`/`EdgeClose` leg targeted drifted its working
    /// snapshot or its [`crate::traits::edge_content_fingerprint`], was missing/
    /// duplicated, or already had an open row an `EdgeOpen` refuses to clobber.
    /// A LOUD, zero-write reject carrying a typed [`WorkingEdgeConflict`]
    /// discriminant — the edge counterpart of [`StorageError::WorkingAdvance`]
    /// (edges anchor on `content_hash`, never a `region_hash`). Callers branch
    /// on the discriminant, NEVER on `Display` text.
    #[error(
        "working-edge conflict on edge {from} -> {to} ({edge_family}{}): {conflict}",
        relation_kind.as_deref().map(|k| format!("/{k}")).unwrap_or_default()
    )]
    WorkingEdgeAdvance {
        /// Source endpoint of the edge identity that failed the CAS.
        from: NodeId,
        /// Target endpoint of the edge identity that failed the CAS.
        to: NodeId,
        /// Structural family of the edge identity.
        edge_family: EdgeFamily,
        /// Dependency verb of the edge identity (`None` off `DependsOn`).
        relation_kind: Option<String>,
        /// Which invariant the open edge row violated (typed, branchable).
        /// `Box`ed to keep [`StorageError`] under clippy's `result_large_err`
        /// size budget (the two-`String` `ContentHash` payload is off the hot
        /// path — every non-erroring storage call would otherwise pay for it).
        conflict: Box<WorkingEdgeConflict>,
    },

    /// [`crate::traits::Storage::advance_working`]/[`advance_working_set`]'s
    /// DEFAULT reject: an adapter that does not back the GDD working band (any
    /// storage double that is not the embedded SQLite adapter) inherits a
    /// fail-loud "unsupported" rather than a silent success. The embedded
    /// adapter OVERRIDES both trait methods with the real in-place primitive
    /// and never returns this.
    ///
    /// [`advance_working_set`]: crate::traits::Storage::advance_working_set
    #[error("working-advance is not supported by this storage adapter")]
    WorkingAdvanceUnsupported,

    /// [`crate::traits::Storage::advance_working_set`] was handed an EMPTY
    /// request set. A GDD intersection fold with no nodes is a caller bug, not
    /// a silent no-op — surfaced LOUD so an empty fold can never be mistaken
    /// for a successful zero-node advance.
    #[error("advance_working_set was given an empty request set")]
    WorkingAdvanceEmptySet,

    /// [`crate::traits::Storage::record_external_facts`] /
    /// `list_external_facts` / `record_doi_binding` / `doi_bindings`'s DEFAULT
    /// reject: an adapter that does not back the external-fact + DOI-binding
    /// side-store (the poisoning defense: `veracity` derives from
    /// external DOI-keyed facts only)
    /// inherits a fail-loud "unsupported" rather than a silent success (write
    /// legs) or a silent empty `Vec` (read legs — which would falsely assert "no
    /// evidence/binding exists"). The embedded SQLite adapter OVERRIDES all four
    /// methods with the real side-store and never returns this. Mirrors the
    /// [`StorageError::WorkingAdvanceUnsupported`] precedent.
    #[error("external-fact side-store is not supported by this storage adapter")]
    ExternalFactsUnsupported,

    /// [`crate::traits::Storage::record_activation`] / `activations`'s DEFAULT
    /// reject: an adapter that does not back the NON-VERSIONED activation
    /// side-table (the third weight axis — the usage signal owned by
    /// `hylla-search`, never carried through `apply()`) inherits a fail-loud
    /// "unsupported" rather than a silent success (write leg) or a silent
    /// empty map (read leg, which would falsely assert "no node was ever
    /// used"). The embedded SQLite adapter OVERRIDES both methods and never
    /// returns this. Mirrors the [`StorageError::ExternalFactsUnsupported`]
    /// precedent.
    #[error("activation side-table is not supported by this storage adapter")]
    ActivationUnsupported,

    /// [`crate::traits::Storage::apply_enrichment_submit`]'s DEFAULT reject: a
    /// summary is ALWAYS embedded, so an adapter that cannot
    /// land the summary and its vector in ONE transaction refuses rather than
    /// landing the text and dropping the vector — which would leave the node
    /// permanently unsearchable by its summary with nothing left to retry. The
    /// embedded SQLite adapter OVERRIDES the method and never returns this.
    /// Mirrors the [`StorageError::ActivationUnsupported`] precedent.
    #[error("atomic summary submit with its embedding is not supported by this storage adapter")]
    EnrichmentSubmitUnsupported,

    /// [`crate::traits::Storage::apply_concept_refine`]'s DEFAULT reject: a
    /// refine lowering spans the corpus scope and N artifact scopes, and partial
    /// per-scope lowering is FORBIDDEN — so an adapter that cannot land every
    /// scope in ONE transaction refuses rather than landing some of them. The
    /// embedded SQLite adapter OVERRIDES the method and never returns this.
    /// Mirrors the [`StorageError::EnrichmentSubmitUnsupported`] precedent.
    #[error("atomic multi-scope concept refine is not supported by this storage adapter")]
    ConceptRefineUnsupported,

    /// [`crate::traits::Storage::apply_cas_forward`]'s DEFAULT reject: an
    /// adapter that cannot read its high-water mark inside the write
    /// transaction cannot promise the write lands above every pinned read, so
    /// it refuses rather than landing in a past a read already saw. The
    /// embedded SQLite adapter OVERRIDES the method and never returns this.
    #[error("a forward CAS write is not supported by this storage adapter")]
    ForwardWriteUnsupported,

    /// [`crate::traits::Storage::apply_forward_at_epoch`] found the batch
    /// scope's mutation epoch was not the one the caller pinned: another write
    /// landed since the caller read what it built the batch from. Nothing was
    /// written; re-read and rebuild. `actual` is `None` for a scope that keeps
    /// no epoch, where a pin can hold nothing.
    #[error(
        "write pinned to mutation epoch {expected} of {scope:?} refused: {}",
        match actual {
            Some(actual) => format!("the scope is at epoch {actual}, so it changed since it was read"),
            None => "the scope keeps no mutation epoch".to_owned(),
        }
    )]
    MutationEpochDrift {
        /// The batch scope.
        scope: Scope,
        /// The epoch the caller read before building the batch.
        expected: u64,
        /// The epoch the write transaction read.
        actual: Option<u64>,
    },

    /// [`crate::traits::Storage::apply_cas`] under
    /// [`crate::CasIntent::VeracityWrite`] (or a plain [`crate::traits::Storage::apply`])
    /// was handed a batch minting a node/edge at a GDD *working-band* snapshot
    /// (`>= SCALE`, off a committed `SCALE` boundary). A veracity write / general
    /// apply targets COMMITTED content, so a working-band row would read as an
    /// open edit session that blocks every later ingest and that an abandon
    /// deletes — rejected LOUD with zero writes. Distinct from
    /// [`StorageError::WorkingAdvance`], the LEGITIMATE GDD edit primitive: this
    /// is the general/veracity path refusing working-band residue it must never
    /// create. Callers branch on the VARIANT, never `Display` text.
    #[error(
        "apply rejected: version_start {snapshot_start} is a GDD working band (>= SCALE, off a committed boundary) — working-band writes go through advance_working/promote_working"
    )]
    WorkingBandApply {
        /// The offending packed `snapshot_start`.
        snapshot_start: i64,
    },

    /// [`crate::traits::Storage::advance_artifact_latest_version`] was handed a
    /// candidate that lands in a GDD *working band* (`>= SCALE`, off a committed
    /// `SCALE` boundary). A head advance records COMMITTED band identity only, so
    /// a working-band candidate is a caller bug. Rejected LOUD on EVERY adapter (the
    /// SQLite adapter's single-statement upsert AND the in-process port double)
    /// with ZERO writes, so the two backends can never diverge on it (F-D1 M1:
    /// a raw-`MAX` upsert would ADVANCE the head to the
    /// working-band value while a band-compare no-ops). Callers branch on the
    /// VARIANT, never `Display` text.
    #[error(
        "advance_artifact_latest_version rejected: candidate {candidate} is a GDD working band (>= SCALE, off a committed boundary) — a head advance records committed identity only"
    )]
    ArtifactAdvanceWorkingBand {
        /// The offending packed candidate snapshot value.
        candidate: i64,
    },

    /// [`crate::traits::Storage::advance_artifact_latest_version`]'s DEFAULT
    /// reject: the non-atomic `get`-check-`upsert` reference body was DELETED
    /// (F-D1 M2) because it silently shipped a NON-atomic lost-update race to any
    /// adapter inheriting it (the hylla-mcp `StorageAdapter`/`CommittedOnlyReads`
    /// wrappers). An adapter that does not back an ATOMIC band-monotonic head
    /// advance now inherits a fail-loud "unsupported" rather than that silent
    /// race; the embedded SQLite adapter, the in-process port double, and the
    /// forwarding wrappers all OVERRIDE it. Mirrors the
    /// [`StorageError::WorkingAdvanceUnsupported`] /
    /// [`StorageError::ExternalFactsUnsupported`] fail-loud-default precedent.
    #[error("atomic advance_artifact_latest_version is not supported by this storage adapter")]
    ArtifactAdvanceUnsupported,

    /// [`crate::traits::Storage::snapshot_time`] / `row_window_times`'s
    /// DEFAULT reject: an adapter that keeps no snapshot times refuses rather
    /// than answering "never made" for a snapshot that exists.
    #[error("snapshot times are not supported by this storage adapter")]
    SnapshotTimesUnsupported,

    /// A pinned identity read cannot fall back to current or broad payload rows.
    #[error("pinned node identity reads are not supported by this storage adapter")]
    NodeIdentityReadUnsupported,

    /// Board facts require a compact projection, never a full-payload fallback.
    #[error("compact work board reads are not supported by this storage adapter")]
    WorkBoardReadUnsupported,

    /// The store's schema version is newer than this build reads: a newer
    /// build wrote it. Nothing was read or written.
    #[error(
        "the graph database is at schema version {found}, which this build does not read (the \
         newest it reads is {supported}); nothing was read or written — open it with a newer Hylla"
    )]
    SchemaTooNew {
        /// The version stamped on the store.
        found: i64,
        /// The newest version this build reads.
        supported: i64,
    },

    /// `feature` has no Compact-format storage yet, and the board file is
    /// Compact ([`crate::BoardFormat::Compact`]). Nothing was read or written.
    /// Compact files are made only by tests until the cutover, which removes
    /// every such refusal.
    #[error("{feature} is not built for a Compact board file yet; nothing was read or written")]
    NotBuiltForCompact {
        /// What the caller asked for.
        feature: &'static str,
    },

    /// `feature` has no Lean-format path yet, and the board file is Lean
    /// ([`crate::BoardFormat::Lean`]). Nothing was read or written. Lean
    /// files are made only by tests until their reads and writes are built.
    #[error("{feature} is not built for a Lean board file yet; nothing was read or written")]
    NotBuiltForLean {
        /// What the caller asked for.
        feature: &'static str,
    },

    /// A keyword read pinned at write `pin` of a Compact board file found a
    /// row of card text closed since the pin. The Compact index holds open
    /// rows only, so it can no longer answer at that pin; the caller reads
    /// again from a newer one. Nothing was returned.
    #[error(
        "the board changed after keyword search pinned write {pin}; nothing was returned, search again"
    )]
    KeywordPinOutrun {
        /// The pin the read was asked at.
        pin: i64,
    },

    /// A keyword read over history, or at a point in no one scope, on a
    /// Compact board file: its index keeps open rows only, so it answers at
    /// the latest write or one pin in one scope. Nothing was read.
    #[error(
        "a Compact board file's keyword index answers at the latest write or one pin in one scope, not over history"
    )]
    KeywordHistoryUnsupported,

    /// The board graph was handed a store that reports no board format
    /// ([`crate::Storage::board_format`] is `None`): a wrapper that does not
    /// forward it, or a store whose schema was never opened. Refused rather
    /// than assumed Legacy, so a Compact file never takes Legacy writes.
    #[error("the storage reports no board format; a wrapper must forward board_format")]
    BoardFormatUnreported,

    /// `feature` exists only on a Compact board file, and this store is a
    /// Legacy board file or a corpus. Nothing was read or written.
    #[error("{feature} exists only on a Compact board file; nothing was read or written")]
    CompactOnly {
        /// What the caller asked for.
        feature: &'static str,
    },

    /// The trait default of a Compact receipt method: a wrapper that does not
    /// forward `method`. Distinct from [`StorageError::CompactOnly`], which is
    /// the store's own answer about its file.
    #[error("{method} is not supported by this storage adapter; a wrapper must forward it")]
    CompactReceiptsUnsupported {
        /// Stable name of the refused [`crate::traits::Storage`] method.
        method: &'static str,
    },

    /// The trait default of [`crate::traits::Storage::work_changes_since`]: a
    /// store or wrapper that does not answer it. The reader does its full read.
    #[error("{method} is not supported by this storage adapter; a wrapper must forward it")]
    WorkChangesUnsupported {
        /// Stable name of the refused [`crate::traits::Storage`] method.
        method: &'static str,
    },

    /// The trait default of [`crate::traits::Storage::work_entry_hits`]: a
    /// store or wrapper that does not answer it. Nothing was read.
    #[error("{method} is not supported by this storage adapter; a wrapper must forward it")]
    WorkEntryHitsUnsupported {
        /// Stable name of the refused [`crate::traits::Storage`] method.
        method: &'static str,
    },

    /// A board receipt was asked for in the corpus scope. A Compact board file
    /// is one board, which is an artifact scope. Nothing was read or written.
    #[error("board receipts live in the board's artifact scope, never the corpus scope")]
    WorkReceiptsNeedArtifactScope,

    /// The stamp at `index` has an empty `field`. Nothing was written.
    #[error("receipt stamp {index} has an empty {field}; nothing was written")]
    WorkReceiptStampInvalid {
        /// Position of the stamp in the caller's batch.
        index: usize,
        /// `"recipient"` or `"at"`.
        field: &'static str,
    },

    /// The trait default of [`crate::traits::Storage::lean_board_write`]: a
    /// store or wrapper that does not forward it. Nothing was written.
    #[error("{method} is not supported by this storage adapter; a wrapper must forward it")]
    LeanWritesUnsupported {
        /// Stable name of the refused [`crate::traits::Storage`] method.
        method: &'static str,
    },

    /// `feature` exists only on a Lean board file, and this store is a
    /// Legacy or Compact board file or a corpus. Nothing was read or written.
    #[error("{feature} exists only on a Lean board file; nothing was read or written")]
    LeanOnly {
        /// What the caller asked for.
        feature: &'static str,
    },

    /// A Lean board write found `item` other than the writer read it:
    /// `expected` is the `changed_seq` the writer gave (`None`: the item
    /// must not exist), `found` the stored one (`None`: no such row).
    /// Nothing was written; the writer reads again.
    #[error(
        "board item {item} changed since it was read (expected {expected:?}, found {found:?}); nothing was written, read it again"
    )]
    LeanWriteDrift {
        /// The item.
        item: String,
        /// What the writer expected.
        expected: Option<i64>,
        /// What the file holds.
        found: Option<i64>,
    },

    /// A Lean board write found the link `link` other than the writer read
    /// it: `expected` is the write number the writer read it opening at
    /// (`None`: the link must not exist), `found` the stored one (`None`:
    /// no such link). Nothing was written; the writer reads again.
    #[error(
        "board link {link} changed since it was read (expected it to open at {expected:?}, found {found:?}); nothing was written, read it again"
    )]
    LeanLinkDrift {
        /// The link: its source, target, family and relation.
        link: String,
        /// The opening write number the writer gave.
        expected: Option<i64>,
        /// The stored one.
        found: Option<i64>,
    },

    /// A Lean board write that breaks a rule of the write itself: `reason`
    /// names it. Nothing was written.
    #[error("a Lean board write was refused: {reason}; nothing was written")]
    LeanWriteInvalid {
        /// The rule the write broke.
        reason: String,
    },

    /// A read-only [`crate::traits::Storage`] VIEW refused `method`: the view
    /// answers content only AT ITS PIN, so a write, or a read it cannot pin,
    /// has no honest answer to give.
    ///
    /// Distinct from every `*Unsupported` variant, which asserts an ADAPTER
    /// CAPABILITY fact — false for a view whose inner store backs the call
    /// perfectly well. The refusal is about the VIEW's policy, not the
    /// backend's reach, and it is LOUD because the alternatives both lie:
    /// forwarding would answer at HEAD under a pinned question, and a silent
    /// success would claim a write the view never performed. Callers branch on
    /// the VARIANT, never `Display` text; `method` names the refused door for
    /// diagnostics only.
    #[error("{method} is refused: this storage view is read-only and answers only at its pin")]
    ReadOnlyView {
        /// Stable name of the refused [`crate::traits::Storage`] method.
        method: &'static str,
    },

    /// [`crate::traits::Storage::promote_working`] was handed a band that is not
    /// a real GDD working band. A promote commits working band
    /// `N` (`>= 1`) to `committed(N+1)`; `band < 1` (band 0 addresses the legacy
    /// RAW committed content in `1..SCALE`, band `< 0` is nonsense) would make
    /// the re-stamp interval `(N*SCALE, (N+1)*SCALE)` select COMMITTED rows and
    /// re-stamp them as if they were working edits (executed band-0/band=-1
    /// probes). Rejected LOUD, zero writes, reusing the single-source
    /// working-band predicate. Callers branch on the VARIANT, never `Display`.
    #[error(
        "promote_working rejected: band {band} is not a GDD working band (working bands start at N >= 1)"
    )]
    PromoteBandInvalid {
        /// The offending band the caller asked to promote.
        band: i64,
    },

    /// [`crate::traits::Storage::promote_working`] was asked to promote a band
    /// AHEAD of the artifact's current session band (session-band
    /// authority, extended to the promote door). The promoted working band `N`
    /// MUST equal the current session band `max(head_committed_band, 1)` — the
    /// ONLY band `advance`/`apply_cas` will mint working rows into. `band` above
    /// that session band (e.g. `promote(100)` over head `1`) matches ZERO
    /// working rows on re-stamp/delete, yet its `snapshot_versions` mapping at
    /// `committed(N+1)` would advance head to a phantom band — BRICKING the
    /// artifact (every subsequent `max(head,1)+1` promote then lands below the
    /// phantom head → permanent `SnapshotVersionConflict`). Loud, zero-write
    /// reject; the below-session case (`band < session_band`) stays
    /// [`StorageError::SnapshotVersionConflict`] (target committed truth already
    /// occupied). Callers branch on the VARIANT, never `Display`.
    #[error(
        "promote_working rejected: band {band} is ahead of the current session band {session_band} \
         (a promote commits exactly the session band max(head, 1))"
    )]
    PromoteBandLeapfrog {
        /// The offending band the caller asked to promote (`> session_band`).
        band: i64,
        /// The artifact's current session band `max(head_committed_band, 1)` —
        /// the only band a promote may commit.
        session_band: i64,
    },

    /// An adapter-internal failure (transport, driver, serialization) that
    /// callers cannot branch on by variant — wrapped opaquely so this crate
    /// never needs to depend on a driver crate to express it.
    #[error("storage backend error: {0}")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync + 'static>),
}

/// The typed discriminant of a [`StorageError::WorkingAdvance`] — the specific
/// invariant the open row violated when [`crate::traits::Storage::advance_working`]
/// ran its compare-and-set. Kept a separate,
/// exhaustively-branchable enum (never a free-text `detail` string) so a GDD
/// caller can react per case — retry on `StaleSeq`, re-anchor on `RegionHash`,
/// fail the session on a corrupt-lineage `MultipleOpenRows` — without ever
/// string-matching.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WorkingAdvanceConflict {
    /// The open row's stored working snapshot is not the one the caller
    /// expected — a concurrent advance moved the seq (or a stale handle). ABA
    /// is closed by this same check: content A→B→A restores `region_hash` but
    /// every advance bumps the seq, so a stale expectation can never match.
    #[error("stale working seq: open row carries snapshot {actual}, caller expected {expected}")]
    StaleSeq {
        /// The packed working snapshot the caller's expectation carried.
        expected: i64,
        /// The packed working snapshot the open row actually carries.
        actual: i64,
    },
    /// The open row's locator anchors a different `region_hash` than the
    /// caller resolved against — a concurrent edit changed this node's content.
    /// Raised for a LOCATED node (one with a byte span).
    #[error("region_hash drift: open row anchors {actual}, caller expected {expected}")]
    RegionHash {
        /// The `region_hash` the caller's expectation carried.
        expected: String,
        /// The `region_hash` the open row's locator actually anchors.
        actual: String,
    },
    /// The open row is LOCATOR-LESS (a paper root / metadata node with no byte
    /// span, hence no `region_hash`) and its
    /// [`hylla_model::content_fingerprint`] no longer matches the caller's
    /// expectation — the content-hash drift guard the metadata-advance path uses
    /// INSTEAD of a `region_hash` compare (the locator-less anchor idiom
    /// of the VeracityWrite path). Replaces the old `NoLocator` hard-reject:
    /// a locator-less node is no longer un-advanceable, it CAS-es on content.
    #[error("content_hash drift: open row hashes {actual}, caller expected {expected}")]
    ContentHash {
        /// The `content_fingerprint` the caller's expectation carried.
        expected: String,
        /// The `content_fingerprint` the locator-less open row actually hashes to.
        actual: String,
    },
    /// No open row exists for the node identity — it was evicted or never
    /// ingested, so there is nothing to advance.
    #[error("no open row for the node identity (evicted or never ingested)")]
    NoOpenRow,
    /// A [`crate::WorkingSetOp::Open`] (mid-session file CREATE / move
    /// DESTINATION) targeted an identity that ALREADY has an open row — the
    /// anti-clobber gate an open asserts (there is no prior row to advance, so
    /// finding one is a live-path/divergence collision, not a silent overwrite).
    /// The whole-file create/move legs pre-check this BEFORE touching disk, so a
    /// caller normally never sees it; it remains the LOUD fold-time reject for a
    /// row that appeared between that pre-check and the atomic open.
    #[error(
        "an open row already exists for the node identity (cannot open a fresh working row over it)"
    )]
    AlreadyOpen,
    /// More than one open row shares the identity — corrupt version lineage
    /// (the crate's "at most one open row per identity" invariant is broken);
    /// surfaced loudly rather than advancing an arbitrary one.
    #[error("multiple open rows for the node identity (corrupt version lineage)")]
    MultipleOpenRows,
    /// One [`crate::traits::Storage::advance_working_set`] batch named the same
    /// node identity twice — a double-advance in ONE atomic fold is ambiguous
    /// (which edit wins, at what seq), so it is a typed zero-write reject
    /// rather than silently applying one and dropping the other.
    #[error("node identity appears more than once in one advance_working_set batch")]
    DuplicateNode,
    /// A [`crate::WorkingSetOp::Open`] carried a `version.snapshot_start` that is
    /// NOT a GDD working band (F-D3s-1a-2 ruling 1): a committed `SCALE`-boundary
    /// snapshot, or a `<= 0` / negative packed value. An `advance_working_set`
    /// open MINTS a working-band row only — committed content is `apply`/
    /// `promote_working`'s job — so minting committed/negative content THROUGH the
    /// working-band leg (bypassing `apply`'s forward-only/dup guards) is a LOUD
    /// zero-write reject (killed probe P2's committed-mint bypass on the node leg).
    #[error("open snapshot {snapshot} is not a GDD working band (committed/negative)")]
    NonWorkingOpenSnapshot {
        /// The offending packed `snapshot_start` the open carried.
        snapshot: i64,
    },
    /// A [`crate::WorkingSetOp::Open`]'s node carried a CLOSED window
    /// (`version.snapshot_end` is `Some`) (F-D3s-1a-2 ruling 3): an open INSERTs a
    /// fresh HEAD row, so a caller-supplied `snapshot_end` would be SILENTLY
    /// coerced to `NULL` (open-coercion). Rejected LOUD, zero writes, so the
    /// intent-vs-effect mismatch can never slip through.
    #[error("open leg was handed a closed window (version_end is set); an open mints a HEAD row")]
    ClosedOpenWindow,
    /// A [`crate::WorkingSetOp::Open`] tried to land AT or BEHIND the node
    /// identity's latest existing window boundary (F-D3s-1a-2 ruling 2, forward
    /// guard): the open row (if any) or the max `snapshot_end` of closed history.
    /// A backward re-open reintroduces the dead overlap (TWO rows resolvable
    /// at one `as_of` — runtime-proven probe S1), so it is a LOUD zero-write
    /// reject. The open must land STRICTLY forward of all prior lineage.
    #[error(
        "backward open: attempted {attempted} at/behind the identity's latest boundary {latest}"
    )]
    BackwardOpen {
        /// The packed `snapshot_start` the open attempted to land at.
        attempted: i64,
        /// The identity's latest existing boundary the open failed to clear.
        latest: i64,
    },
    /// A [`crate::WorkingSetOp::Open`]'s INSERT collided with an existing row's
    /// primary key (`snapshot_start` reused) (F-D3s-1a-2 ruling 3): the raw SQLite
    /// `SQLITE_CONSTRAINT_PRIMARYKEY` (1555) / `UNIQUE` (2067) surfaced as an
    /// opaque `Backend` error on this path is mapped to this typed conflict so a
    /// GDD caller branches on it. The forward guard normally makes this
    /// unreachable; it stays as a fail-loud belt-and-suspenders for a racing
    /// re-open at a reused seq.
    #[error(
        "open snapshot {snapshot} reuses an existing row's version_start (primary-key/unique conflict)"
    )]
    SeqReused {
        /// The packed `snapshot_start` that collided with an existing row.
        snapshot: i64,
    },
    /// A [`crate::WorkingSetOp::Open`] carried a `snapshot_start` whose BAND is
    /// not the artifact's current SESSION band (W11-5b). A
    /// working-band mint MUST open at `max(artifact_head_committed_band, 1)` —
    /// the ONE authoritative in-txn head source. A RETIRED band
    /// (below head — the executed P3 shape: a second session opening
    /// `working(1,1)` AFTER promote #1 advanced head to 2, which mints an
    /// un-promotable edit reconcile then silently deletes) OR a FUTURE/leapfrog
    /// band (above head — the executed P7 shape: opening `working(100,1)` over
    /// head 1, which commits into a band with no committed lineage) is a LOUD
    /// zero-write reject. `gdd next_working` predicts this band caller-side;
    /// storage ENFORCES it here so a mis-predicted band can never strand working
    /// state. Distinct from [`Self::NonWorkingOpenSnapshot`] (which rejects a
    /// non-working-band VALUE); this rejects a working-band value in the WRONG band.
    #[error(
        "session-band mismatch: open lands in band {got_band} but the artifact session band is \
         {expected_band} (mint band must equal max(head_committed_band, 1))"
    )]
    SessionBandMismatch {
        /// The artifact's current session band `max(head_committed_band, 1)`.
        expected_band: i64,
        /// The band the open's `snapshot_start` actually landed in.
        got_band: i64,
    },
}

/// The typed discriminant of a [`StorageError::WorkingEdgeAdvance`] — the
/// specific invariant an EDGE identity's open working row violated during an
/// `EdgeOpen`/`EdgeClose` leg of [`crate::traits::Storage::advance_working_set`]
/// (D3s-1a). A separate enum from [`WorkingAdvanceConflict`] because edges carry
/// NO locator: their drift anchor is
/// [`crate::traits::edge_content_fingerprint`] ([`WorkingEdgeConflict::ContentHash`]),
/// never a node's `region_hash` (a located node's
/// [`WorkingAdvanceConflict::RegionHash`]). Exhaustively branchable (never a
/// free-text string) so a GDD caller reacts per case.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WorkingEdgeConflict {
    /// The open edge row's stored working snapshot is not the one the caller
    /// expected — a concurrent close/re-open moved the seq (or a stale handle).
    /// The seq/ABA guard mirroring [`WorkingAdvanceConflict::StaleSeq`].
    #[error(
        "stale working seq: open edge row carries snapshot {actual}, caller expected {expected}"
    )]
    StaleSeq {
        /// The packed working snapshot the caller's expectation carried.
        expected: i64,
        /// The packed working snapshot the open edge row actually carries.
        actual: i64,
    },
    /// The open edge row's content hashes to a different
    /// [`crate::traits::edge_content_fingerprint`] than the caller resolved
    /// against — a concurrent edit changed this edge's content. The locator-less
    /// drift guard replacing a node's `region_hash` compare.
    #[error("content_hash drift: open edge row hashes {actual}, caller expected {expected}")]
    ContentHash {
        /// The `content_hash` the caller's expectation carried.
        expected: String,
        /// The `content_hash` the open edge row actually hashes to.
        actual: String,
    },
    /// No open row exists for the edge identity — it was closed or never
    /// opened, so an `EdgeClose` has nothing to close.
    #[error("no open row for the edge identity (closed or never opened)")]
    NoOpenRow,
    /// An `EdgeOpen` (mid-session relationship CREATE / move-dest re-link)
    /// targeted an edge identity that ALREADY has an open row — the anti-clobber
    /// gate an open asserts (there is no prior row to advance, so finding one is
    /// a live-path/divergence collision, not a silent overwrite).
    #[error(
        "an open row already exists for the edge identity (cannot open a fresh working edge row over it)"
    )]
    AlreadyOpen,
    /// More than one open row shares the edge identity — corrupt version lineage
    /// (the crate's "at most one open row per identity" invariant is broken);
    /// surfaced loudly rather than closing an arbitrary one.
    #[error("multiple open rows for the edge identity (corrupt version lineage)")]
    MultipleOpenRows,
    /// One [`crate::traits::Storage::advance_working_set`] batch named the same
    /// edge identity twice — a double-op on one identity in ONE atomic fold is
    /// ambiguous, so it is a typed zero-write reject.
    #[error("edge identity appears more than once in one advance_working_set batch")]
    DuplicateEdge,
    /// A [`crate::WorkingSetOp::EdgeOpen`] carried a `version.snapshot_start` that
    /// is NOT a GDD working band (F-D3s-1a-2 ruling 1): a committed `SCALE`-
    /// boundary snapshot, or a `<= 0` / negative packed value. An edge open is
    /// MINT-ONLY (D3s-1a) — it opens a working-band row only — so minting a
    /// committed/negative edge row THROUGH the working-band leg (bypassing
    /// `apply`'s guards) is a LOUD zero-write reject (killed probe P2's executed
    /// `committed(3)` edge-mint bypass).
    #[error("edge open snapshot {snapshot} is not a GDD working band (committed/negative)")]
    NonWorkingOpenSnapshot {
        /// The offending packed `snapshot_start` the edge open carried.
        snapshot: i64,
    },
    /// A [`crate::WorkingSetOp::EdgeClose`] matched a COMMITTED open edge row
    /// (F-D3s-1a-2 ruling 1): D3s-1a edges are MINT-ONLY, so an edge close targets
    /// only a WORKING open row this (or a prior) fold opened. Closing a committed
    /// edge row is `apply`/`promote`'s job — doing it through the working-band leg
    /// (killed probe P1) is a LOUD zero-write reject, making the mint-only doc TRUE.
    #[error(
        "edge close matched a committed open row at {snapshot}; committed closes are apply/promote's job"
    )]
    CommittedClose {
        /// The committed packed `snapshot_start` the matched open row carried.
        snapshot: i64,
    },
    /// A [`crate::WorkingSetOp::EdgeOpen`]'s edge carried a CLOSED window
    /// (`version.snapshot_end` is `Some`) (F-D3s-1a-2 ruling 3): the open would
    /// SILENTLY coerce it to an open HEAD row. Rejected LOUD, zero writes.
    #[error(
        "edge open leg was handed a closed window (version_end is set); an open mints a HEAD row"
    )]
    ClosedOpenWindow,
    /// A [`crate::WorkingSetOp::EdgeOpen`] tried to land AT or BEHIND the edge
    /// identity's latest existing window boundary (F-D3s-1a-2 ruling 2, forward
    /// guard): a backward re-open reintroduces the dead overlap (probe S1),
    /// so it is a LOUD zero-write reject. The open must land STRICTLY forward.
    #[error(
        "backward edge open: attempted {attempted} at/behind the identity's latest boundary {latest}"
    )]
    BackwardOpen {
        /// The packed `snapshot_start` the edge open attempted to land at.
        attempted: i64,
        /// The identity's latest existing boundary the open failed to clear.
        latest: i64,
    },
    /// A [`crate::WorkingSetOp::EdgeOpen`]'s INSERT collided with an existing
    /// row's primary key (`snapshot_start` reused) (F-D3s-1a-2 ruling 3): the raw
    /// SQLite `SQLITE_CONSTRAINT_PRIMARYKEY` (1555) / `UNIQUE` (2067) is mapped to
    /// this typed conflict so a caller branches on it (the forward guard normally
    /// makes it unreachable; kept as a fail-loud belt-and-suspenders).
    #[error(
        "edge open snapshot {snapshot} reuses an existing row's version_start (primary-key/unique conflict)"
    )]
    SeqReused {
        /// The packed `snapshot_start` that collided with an existing row.
        snapshot: i64,
    },
    /// A [`crate::WorkingSetOp::EdgeOpen`] carried a `snapshot_start` whose BAND
    /// is not the artifact's current SESSION band (W11-5b) — the
    /// edge counterpart of [`WorkingAdvanceConflict::SessionBandMismatch`]. An
    /// edge mint MUST open at `max(artifact_head_committed_band, 1)` (the
    /// in-txn head source); a RETIRED band (below head, P3) or a
    /// FUTURE/leapfrog band (above head, P7) is a LOUD zero-write reject so a
    /// mis-predicted `gdd next_working` band can never strand a working edge in a
    /// band with no committed lineage / an un-promotable retired band. Distinct
    /// from [`Self::NonWorkingOpenSnapshot`] (non-working VALUE); this rejects a
    /// working-band value in the WRONG band.
    #[error(
        "session-band mismatch: edge open lands in band {got_band} but the artifact session band \
         is {expected_band} (mint band must equal max(head_committed_band, 1))"
    )]
    SessionBandMismatch {
        /// The artifact's current session band `max(head_committed_band, 1)`.
        expected_band: i64,
        /// The band the edge open's `snapshot_start` actually landed in.
        got_band: i64,
    },
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeIdBuilder, Scope};
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn artifact_not_found_displays_the_ref() {
        let r = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let err = StorageError::ArtifactNotFound(r);
        assert_eq!(
            err.to_string(),
            "artifact not found: github.com/me/foo@main"
        );
    }

    #[test]
    fn node_not_found_displays_scope_and_id() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).segment("f").build();
        let err = StorageError::NodeNotFound {
            scope: Scope::Artifact(artifact),
            id,
        };
        assert!(err.to_string().starts_with("node not found in scope"));
    }

    #[test]
    fn backend_error_wraps_and_preserves_source() {
        let inner = std::io::Error::other("disk full");
        let err = StorageError::Backend(Box::new(inner));
        assert!(err.to_string().contains("storage backend error"));
        assert!(std::error::Error::source(&err).is_some());
    }

    #[test]
    fn snapshot_version_conflict_displays_key_and_is_branchable() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let err = StorageError::SnapshotVersionConflict {
            artifact: artifact.clone(),
            snapshot: 2_000_000,
        };
        assert_eq!(
            err.to_string(),
            "snapshot-version mapping already recorded for github.com/me/foo@main at snapshot 2000000"
        );
        assert!(matches!(
            err,
            StorageError::SnapshotVersionConflict { artifact: a, snapshot }
                if a == artifact && snapshot == 2_000_000
        ));
    }

    /// The port `Display` is one of two renderers of the remedy, and the
    /// operator pastes what it prints. Oracle is the SHELL's own tokenization:
    /// nine tokens, each hostile value arriving whole and inert.
    #[test]
    fn remedy_quoting_keeps_a_hostile_key_to_one_argv_element_each() {
        let artifact = ArtifactRef {
            artifact_id: "github.com/me/foo bar;touch pwned".into(),
            branch: "de'v\"$(id)`id`".into(),
        };
        let rendered = StorageError::IngestPayloadVersionUnsupported {
            artifact: artifact.clone(),
            candidate: 3_000_000,
            found: 9,
            expected: 1,
        }
        .to_string();
        let (_, remedy) = rendered
            .rsplit_once("remedy: ")
            .expect("refusal renders a remedy");
        let tokens = shlex::split(remedy).expect("remedy is shell-parseable");
        assert_eq!(
            tokens,
            vec![
                "hylla".to_owned(),
                "ingest".to_owned(),
                "abandon".to_owned(),
                "--artifact-id".to_owned(),
                artifact.artifact_id.to_string(),
                "--branch".to_owned(),
                artifact.branch.to_string(),
                "--candidate".to_owned(),
                "3000000".to_owned(),
            ]
        );
    }

    /// A control byte survives no quoting scheme, so the only safe render is no
    /// command. The property is UNRUNNABLE, not unbranded: a fallback naming no
    /// binary of ours is still a shell command if it lexes as one, so the oracle
    /// is the lexer — an incomplete line has no command for a shell to run.
    #[test]
    fn remedy_quoting_refuses_to_render_a_command_for_a_control_byte_key() {
        for artifact in [
            ArtifactRef {
                artifact_id: "github.com/me/foo\u{0}bar".into(),
                branch: "main".into(),
            },
            ArtifactRef {
                artifact_id: "github.com/me/foo".into(),
                branch: "ma\nin".into(),
            },
            ArtifactRef {
                artifact_id: "github.com/me/foo".into(),
                branch: "ma\u{7f}in".into(),
            },
        ] {
            let remedy = abandon_ingest_remedy(&artifact, 3_000_000);
            assert!(
                shlex::split(&remedy).is_none(),
                "fallback lexes as a runnable command line: {remedy:?}"
            );
            assert!(
                !remedy.bytes().any(|b| b < 0x20 || b == 0x7f),
                "control byte reached the rendered string: {remedy:?}"
            );
        }
    }

    /// A key needing no quoting must stay byte-identical, or every consumer
    /// matching on the remedy text breaks.
    #[test]
    fn remedy_quoting_leaves_an_ordinary_key_unchanged() {
        let artifact = ArtifactRef::new("github.com/me/foo", "dev").unwrap();
        assert_eq!(
            abandon_ingest_remedy(&artifact, 3_000_000),
            "hylla ingest abandon --artifact-id github.com/me/foo --branch dev --candidate 3000000"
        );
    }

    /// The refused door's NAME is the diagnostic half of this refusal — a
    /// caller reading "read-only" without knowing which method it lost cannot
    /// act. Branchability is the other half: the policy must be reachable by
    /// variant, never by matching the sentence.
    #[test]
    fn read_only_view_displays_the_method_and_is_branchable() {
        let err = StorageError::ReadOnlyView {
            method: "apply_cas",
        };
        assert_eq!(
            err.to_string(),
            "apply_cas is refused: this storage view is read-only and answers only at its pin"
        );
        assert!(matches!(
            err,
            StorageError::ReadOnlyView { method } if method == "apply_cas"
        ));
    }

    /// The clobber vocabulary is a wire contract in practice: an adapter renders
    /// it, the double mirrors it, the shared contract suite asserts it against
    /// both, and the MCP boundary renders the typed cause's remedy clause to
    /// hand an agent something actionable.
    ///
    /// Downstream readers DO hold the port to a spelling, unevenly, which is
    /// why the bytes are pinned here rather than left to them.
    /// [`ClobberRemedy::EnrichmentSubmit`] and [`REMEDY_MARKER`] are asserted
    /// verbatim END TO END through the real adapter by hylla-mcp
    /// (`working_clobber_refusal_carries_the_real_adapters_remedy_tail`);
    /// [`ClobberRemedy::Ingest`] and [`ClobberRemedy::ConceptSubmit`] are
    /// asserted verbatim by hylla-cli and hylla-mcp over details their own
    /// fixtures build, which pins the spelling but not the producer;
    /// [`ClobberRemedy::GddSession`] is pinned NOWHERE but here. So a reworded
    /// arm must be a deliberate edit to this test, never a silent drift.
    ///
    /// Ranges over [`ClobberRemedy::ALL`] and [`WindowBound::ALL`] through a
    /// total match: a new variant must SUPPLY its spelling here to compile, so
    /// there is no bare arm that ships unpinned text.
    #[test]
    fn the_clobber_vocabulary_is_pinned_to_its_exact_bytes() {
        assert_eq!(REMEDY_MARKER, "To proceed:");
        for remedy in ClobberRemedy::ALL {
            let pinned = match remedy {
                ClobberRemedy::Ingest => "commit the GDD session, or abandon it, then re-ingest",
                ClobberRemedy::GddSession => {
                    "edit this identity through the session's working overlay (advance_working), \
                     or promote the session before writing it in the committed band"
                }
                ClobberRemedy::EnrichmentSubmit => {
                    "re-request enrichment context once the GDD session has promoted, then \
                     resubmit against the fresh anchors"
                }
                ClobberRemedy::ConceptSubmit => {
                    "resubmit this concept once the GDD session on the artifact has promoted or \
                     been abandoned"
                }
            };
            assert_eq!(
                remedy.to_string(),
                pinned,
                "{remedy:?} drifted from its pinned spelling"
            );
        }
        for bound in WindowBound::ALL {
            let pinned = match bound {
                WindowBound::Start => "version_start",
                WindowBound::End => "version_end",
            };
            assert_eq!(
                bound.to_string(),
                pinned,
                "{bound:?} drifted from the column it names"
            );
        }
    }

    /// An arm whose Display AND pinned literal are BOTH copied from a sibling
    /// satisfies the ranging pin test above — the two sides agree, so equality
    /// says nothing — while handing a caller a remedy naming a door it has no
    /// authority over. Distinctness is the property that catches that, over the
    /// same [`ClobberRemedy::ALL`].
    #[test]
    fn every_remedy_arm_is_covered_by_the_pinned_vocabulary() {
        let mut seen: Vec<String> = Vec::new();
        for remedy in ClobberRemedy::ALL {
            let rendered = remedy.to_string();
            assert!(!rendered.is_empty(), "{remedy:?} renders no remedy text");
            assert!(
                !seen.contains(&rendered),
                "{remedy:?} renders a sibling arm's remedy: {rendered}"
            );
            seen.push(rendered);
        }
        assert_eq!(seen.len(), ClobberRemedy::ALL.len());
    }

    /// The cause is the branch point, so it must survive rendering: a caller
    /// reading only the message still learns which refusal it hit, and the
    /// remedy an agent is handed comes from the typed field, never the detail.
    #[test]
    fn cas_drift_renders_its_cause_and_exposes_the_remedy_typed() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).segment("f").build();
        let err = StorageError::CasDrift {
            id: id.clone(),
            cause: CasDriftCause::WindowOverlap,
            detail: "incoming node window [3,HEAD) overlaps the closed window [1,5)".into(),
        };
        assert_eq!(
            err.to_string(),
            format!(
                "CAS refusal on node {id} (window-overlap): incoming node window [3,HEAD) \
                 overlaps the closed window [1,5)"
            )
        );
        for cause in CasDriftCause::ALL {
            let expected = match cause {
                CasDriftCause::WorkingBandClobber { remedy }
                | CasDriftCause::FrontierMidEdit { remedy } => Some(remedy),
                CasDriftCause::AnchorDrift
                | CasDriftCause::TargetAbsent
                | CasDriftCause::MalformedIntent
                | CasDriftCause::WorkingBandAuthority
                | CasDriftCause::WindowOverlap
                | CasDriftCause::CorruptHistory
                | CasDriftCause::StaleSnapshot => None,
            };
            assert_eq!(cause.remedy(), expected, "{cause:?}");
        }
        assert_eq!(
            CasDriftCause::FrontierMidEdit {
                remedy: ClobberRemedy::EnrichmentSubmit
            }
            .remedy_clause()
            .as_deref(),
            Some(
                "To proceed: re-request enrichment context once the GDD session has promoted, \
                 then resubmit against the fresh anchors."
            )
        );
        assert_eq!(CasDriftCause::AnchorDrift.remedy_clause(), None);
    }

    /// Two causes rendering one tag would collapse the distinction a log reader
    /// or a declared workflow routes on.
    #[test]
    fn every_cas_drift_cause_renders_a_distinct_tag() {
        let mut seen: Vec<String> = Vec::new();
        for cause in CasDriftCause::ALL {
            let tag = cause.to_string();
            assert!(!seen.contains(&tag), "{cause:?} reuses tag {tag}");
            seen.push(tag);
        }
    }

    #[test]
    fn validation_error_converts_via_from() {
        let node_err = hylla_model::NodeError::EmptyKind {
            id: hylla_model::NodeCore::default().id,
        };
        let cs_err = hylla_model::ChangeSetError::Node(node_err);
        let err: StorageError = cs_err.into();
        assert!(matches!(err, StorageError::Validation(_)));
    }
}
