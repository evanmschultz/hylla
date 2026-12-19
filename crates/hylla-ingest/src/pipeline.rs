//! `IngestPipeline` — the top-level ingest entry point: walks a repo root,
//! routes+builds every surviving file, lands the structural batch through
//! [`Storage::apply`], persists an optional atomic embedding-outcome batch,
//! and advances the artifact head last — after first enforcing the
//! forward-only re-ingest guard:
//! a version that is not strictly forward of the artifact's currently-recorded
//! `latest_version` is rejected with a structured [`IngestError::NotForward`]
//! BEFORE any walking/building/writing happens, so a rejected re-ingest is a
//! pure no-op rather than a partial side effect that needs cleaning up.
//!
//! # Parallelism
//! Building is a bounded-parallel fan-out, not a serial for-loop:
//! `Route::Bage` files (code/markdown, `Send`-safe) parse+build across a
//! `tokio::task::JoinSet` of at most [`default_concurrency`] workers that
//! share one [`FileParser`] and a read-only [`Storage`] handle; `Route::Doc`
//! files stay serial because their [`DocLoader`] is not `Send`. Workers only
//! PRODUCE nodes/edges; persistence stays serial and ordered after all workers:
//! structural apply, optional atomic embedding outcomes, report validation,
//! artifact-head advance. Per-file results are reassembled in walk order
//! (never completion order), so the emitted `ChangeSet` and [`IngestReport`]
//! are byte-identical to a serial run regardless of how tasks interleave.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;
use std::sync::Arc;
#[cfg(test)]
use std::sync::atomic::{AtomicBool, Ordering};

use bage::lsp::{RequestTraceEvent, RequestTraceSink};
use camino::{Utf8Path, Utf8PathBuf};
use futures::StreamExt;
use hylla_doc::DocLoader;
use hylla_model::{
    ArtifactRef, ChangeSet, Edge, EdgeQuery, Node, NodeId, NodeQuery, Scope, Snapshot,
    SnapshotPredicate,
};
use hylla_storage::{
    BlobStore, INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestCheckpoint,
    IngestCheckpointState, IngestFinalize, SnapshotVersion, Storage, StorageError,
};
use sha2::{Digest, Sha256};
use thiserror::Error;
use tokio::task::JoinSet;

use crate::Route;
use crate::builder::{BuildOutput, LanguageContainers, build_containers};
use crate::cancel::CancelToken;
use crate::embedding::{
    ContentEmbeddingRuntime, EmbeddingCapability, EmbeddingLowerError, EmbeddingPlan,
    EmbeddingPlanError, EmbeddingResolveError, EmbeddingUnits, eligible_content_count,
    lower_content_outcomes, plan_content_embeddings, refuse_over_cap_preflight,
    resolve_embedding_inputs,
};
use crate::ignore_list::CallIgnore;
use crate::lsp::bodies::DeclaredBodyError;
use crate::lsp::calls::CallEdgeError;
#[cfg(test)]
use crate::lsp::calls::LSP_CALLS_PROVENANCE;
use crate::lsp::detect::{
    self as lsp_detect, DetectedServer, LanguageServerMissing, LanguageServers,
};
use crate::lsp::documents::Documents;
use crate::lsp::implements::ImplementsEdgeError;
use crate::lsp::imports::ImportEdgeError;
use crate::lsp::passes::{self as lsp_passes, PassError};
use crate::lsp::pool::{LspSessionPool, SessionKey, SessionLease, warn_close_failures};
use crate::lsp::re_exports::ReExportError;
use crate::lsp::ready::ReadyGates;
use crate::lsp::session::LanguageServerSessionError;
use crate::lsp::symbols::ContainmentDepth;
use crate::parser::{FileFacts, FileParser};
use crate::plan::{MintedKinds, PlanGate, PlanRefusal, plan_of};
use crate::report::{
    ContentSplitReport, EmbeddingReceiptSeed, EmbeddingRuleProvenance, EmbeddingRunReportError,
    IngestReport, ServerWithoutReadySignal, UnservedLanguage,
};
use crate::runner::{
    self, BageBuildError, FileBuildOutput, FileOutcome, RunFileError, build_bage_file,
};
use crate::skiplist::{SkipList, SkipListReport};
use crate::source::SourceTree;
use crate::surfaces::gh_actions::{GhActionsError, GhActionsWalker, SurfaceWalker};
use crate::surfaces::lockfile::{LockfileError, LockfileWalker};
use crate::unparseable::{ArtifactTypeCover, Unparseable, UnsupportedLanguage};
use crate::walker::{self, WalkError, WalkedFile};

mod checkpoint_digest;
mod checkpoint_receipt;

mod call_coverage;
pub use call_coverage::{CallCoverage, CallsNotAnswered};

use checkpoint_digest::{EmbeddingRequest, RequestDigestInput, request_digest, write_digest};
use checkpoint_receipt::{
    ReceiptSeed, assemble_report, decode_result, decode_seed, encode_result, encode_seed,
};

/// Upper bound on concurrently-building `Route::Bage` files when a caller does
/// not override it: the host's available parallelism (falling back to `4` when
/// the platform cannot report it). Bounded — never an unlimited fan-out —
/// and per-file work is CPU-bound bage parsing plus a handful
/// of storage reads, so matching core count is the sensible default absent a
/// tuned config key (no `hylla-config` dependency in this crate today).
pub fn default_concurrency() -> usize {
    std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
}

/// Binds a surface-owned stable operation identity into the canonical ingest
/// request without changing the base digest schema used by existing callers.
///
/// Length-prefixing the opaque identity keeps concatenation injective. The
/// output remains the port's canonical lowercase SHA-256 token.
fn bind_operation_identity(
    request: hylla_storage::IngestDigest,
    operation_identity: Option<&[u8]>,
) -> hylla_storage::IngestDigest {
    let Some(identity) = operation_identity else {
        return request;
    };
    let mut hash = Sha256::new();
    hash.update(b"hylla.ingest.operation-identity/v1");
    hash.update(request.as_str().as_bytes());
    hash.update(
        u64::try_from(identity.len())
            .expect("usize operation-identity length fits u64")
            .to_be_bytes(),
    );
    hash.update(identity);
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = hash.finalize();
    let mut encoded = String::with_capacity(64);
    for byte in digest {
        encoded.push(char::from(HEX[usize::from(byte >> 4)]));
        encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
    }
    hylla_storage::IngestDigest::new(encoded)
        .expect("SHA-256 lower-hex output is a canonical ingest digest")
}

/// The artifact holds GDD working rows — an open edit session — so the ingest
/// refused with nothing written. Ingest REFUSES rather than sweeping them: the
/// product goal is that agents edit through GDD tools instead of their
/// built-in file tools, and that holds only while a session survives an
/// ordinary re-ingest. Deleting the rows to make room for candidate work is
/// silent data loss.
///
/// No live-vs-stranded discrimination is attempted: nothing in the band
/// records process presence, so "stranded" is unprovable here and the refusal
/// covers both. Recovering a genuinely abandoned band is an explicit user act
/// (GDD abandon), never an ingest side effect.
///
/// One type, serialized as-is, so every ingest surface hands a caller the same
/// fields to branch on. The message carries ONE next action; the fields carry
/// the detail.
#[derive(Debug, Clone, PartialEq, Eq, Error, serde::Serialize)]
#[error(
    "ingest stopped: {artifact} has unsaved edits. Save them (gdd commit) or drop them (gdd abandon), then ingest again."
)]
pub struct EditSessionOpen {
    /// The artifact whose edit session blocked the ingest.
    pub artifact: ArtifactRef,
    /// Committed band the session's working rows scale within.
    pub band: i64,
    /// Working rows the session holds (nodes + edges).
    pub row_count: u64,
}

/// Errors from one [`IngestPipeline::ingest`] call. Generic over the
/// configured `DocLoader`'s error type `LE` — every other failure mode goes
/// through the storage port's own [`StorageError`], already a single
/// concrete type shared by every adapter.
#[derive(Debug, Error)]
pub enum IngestError<LE>
where
    LE: std::error::Error + Send + Sync + 'static,
{
    /// Nodes were built for a language the supplied unit declaration never
    /// names, so no declared rule governs their embedding.
    #[error(transparent)]
    UndeclaredLanguageRule(#[from] crate::embedding::UndeclaredLanguageRule),
    /// The ingest root is a file, not a directory. A file root has no
    /// root-relative name of its own, so no name rule (an env file's above
    /// all) could see it; refused before anything opens or reads it.
    #[error(
        "ingest refused: {repo} is a file, not a directory. Nothing was read. Name the directory that holds it"
    )]
    RootNotADirectory {
        /// The root as the caller spelled it.
        repo: Utf8PathBuf,
    },
    /// The repo walk itself failed (I/O, non-UTF-8 path).
    #[error("walk {repo}: {source}")]
    Walk {
        /// The repo root that failed to walk.
        repo: Utf8PathBuf,
        #[source]
        source: WalkError,
    },
    /// The host's [`PlanGate`] refused what the walk found. Raised after the
    /// walk and before the first write, so the store is untouched.
    #[error(transparent)]
    PlanRefused(PlanRefusal),
    /// The walk found files Hylla cannot parse. Raised before the first write
    /// and before any other refusal about what the walk found: no rule a user
    /// declares can make these files parse.
    #[error(transparent)]
    Unparseable(#[from] crate::unparseable::Unparseable),
    /// The walk found code in a language the settings do not declare. Raised
    /// before the first write, right after [`Self::Unparseable`].
    #[error(transparent)]
    UnsupportedLanguage(#[from] crate::unparseable::UnsupportedLanguage),
    /// The walk found more than one kind of refusal: every one is named in
    /// the same pass, with one ignore list that leaves all of it out. Raised
    /// before the first write. A single kind is raised as itself.
    #[error(transparent)]
    Refused(Box<crate::unparseable::Refused>),
    /// The walk found kinds the declared artifact type does not cover. Raised
    /// before the first write.
    #[error(transparent)]
    TypeDoesNotCover(#[from] crate::unparseable::TypeDoesNotCover),
    /// The ingest would split at a size its declared artifact type does not
    /// declare. Raised before the walk and every write.
    #[error(transparent)]
    TypeSplitMismatch(#[from] crate::unparseable::TypeSplitMismatch),
    /// Files a text route reached cannot be built as that route: not UTF-8, a
    /// `.jsonl` line that is not one JSON value, or a character longer than
    /// the declared size. Raised before the first write.
    #[error(transparent)]
    TextRoute(#[from] crate::unparseable::TextRouteRefusal),
    #[error(transparent)]
    RequestTrace(#[from] crate::lsp::trace::TraceError),
    #[error("{primary}; additionally, {trace}")]
    IngestAndRequestTrace {
        #[source]
        primary: Box<Self>,
        trace: crate::lsp::trace::TraceError,
    },
    /// Reading the artifact's prior recorded version failed for a reason
    /// other than "no such artifact yet" — that expected first-ingest case
    /// is handled without erroring, see [`IngestPipeline::ingest`].
    #[error("read prior artifact state: {0}")]
    ReadArtifact(#[source] StorageError),
    /// Forward-only guard rejection: `attempted` is not
    /// strictly greater than the artifact's currently-recorded `current`
    /// version. Raised BEFORE any walking/building/writing, so a rejected
    /// re-ingest never has a partial side effect to clean up.
    #[error(
        "re-ingest rejected: version {attempted} is not forward of the artifact's current version {current} (forward-only ingest)"
    )]
    NotForward {
        /// The version this call attempted to ingest at.
        attempted: i64,
        /// The artifact's currently-recorded `latest_version`.
        current: i64,
    },
    /// The ingest `version`
    /// snapshot is NOT COMMITTED — a committed snapshot is a NON-NEGATIVE
    /// integer multiple of [`Snapshot::SCALE`] (`value >= 0 && value % SCALE
    /// == 0`). This variant covers BOTH non-committed shapes: a working
    /// sub-sequence (`value % SCALE != 0`) AND a NEGATIVE multiple of SCALE
    /// (e.g. `Snapshot::new(-SCALE)` — `is_working()` is FALSE for it, yet it
    /// is not a committed band; [`Snapshot::committed`] rejects the same value
    /// as [`hylla_model::ModelError::SnapshotBandNegative`]). Structural ingest
    /// records COMMITTED identity only (ingest-count semantics, committed =
    /// integer×SCALE; the Unix-timestamp default was KILLED). Validated UP
    /// FRONT — before the forward guard / walk / apply — so a
    /// rejected ingest is a pure no-op (zero mutation). This is what makes the
    /// pre-apply raw-value forward guard coherent with the atomic band-compare
    /// head advance: on a committed value raw-compare ≡ band-compare, so a
    /// stale meta can never let a same-band re-ingest rewrite graph content in
    /// place.
    #[error(
        "ingest rejected: snapshot {attempted} is not committed (not a NON-NEGATIVE integer multiple of {scale}; working-band or negative snapshots carry no committed identity at the ingest entry)"
    )]
    NonCommittedSnapshot {
        /// The non-committed snapshot value the call attempted to ingest at.
        attempted: i64,
        /// The scale factor: a committed snapshot is a non-negative multiple.
        scale: i64,
    },
    /// The optional atomic publication intent targets a different snapshot
    /// than the structural candidate. Rejected at the entry boundary before
    /// storage reads/writes, filesystem walking, blob calls, or provider work.
    #[error(
        "ingest publication mapping snapshot {mapping_snapshot} does not match candidate snapshot {candidate}"
    )]
    PublicationSnapshotMismatch {
        /// Committed structural snapshot this ingest would apply.
        candidate: i64,
        /// Snapshot carried by the rejected publication mapping.
        mapping_snapshot: i64,
    },
    /// This commit is already ingested for this artifact and branch. One commit
    /// maps to one snapshot, so publishing it again could only fail after the
    /// write; refusing first leaves the corpus as it was.
    #[error(
        "commit {git_hash} is already ingested as snapshot {existing_snapshot}. Nothing was written. Commit a change, then ingest again"
    )]
    CommitAlreadyIngested {
        /// The commit this ingest would have published.
        git_hash: String,
        /// The committed snapshot that commit already maps to.
        existing_snapshot: i64,
    },
    /// The commit the branch names reaches the newest commit this branch line
    /// ingested only through a merged side: it came from a side line. Raised
    /// before any write.
    #[error(
        "ingest refused: commit {commit} on branch {branch} came from a side line: the newest commit ingested on that branch, {newest}, is in its history only through a merge, not on its first-parent line. Nothing was written. Ingest it under its own branch: check it out on a branch of its own, then run `hylla ingest repo {repo} --artifact-id {artifact_id}`",
        branch = .artifact.branch,
        artifact_id = .artifact.artifact_id
    )]
    SideCommit {
        /// The commit the checked-out branch names.
        commit: String,
        /// The newest commit ingested on the branch line.
        newest: String,
        /// The root the ingest read.
        repo: Utf8PathBuf,
        /// The artifact and branch line the ingest targeted.
        artifact: ArtifactRef,
    },
    /// The branch's history was rewritten (amended, rebased or reset):
    /// commits this branch line ingested are no longer on its first-parent
    /// line. Raised before any write.
    #[error(
        "ingest refused: the history of branch {branch} was rewritten: its tip {tip} no longer has these ingested commits on its first-parent line: {lost}. Nothing was written. Ingest it under its own branch: check it out on a branch of its own, then run `hylla ingest repo {repo} --artifact-id {artifact_id}`",
        branch = .artifact.branch,
        artifact_id = .artifact.artifact_id,
        lost = .lost.join(", ")
    )]
    HistoryRewritten {
        /// The commit the checked-out branch names.
        tip: String,
        /// Every ingested commit off the tip's first-parent line, in the
        /// order they were ingested.
        lost: Vec<String>,
        /// The root the ingest read.
        repo: Utf8PathBuf,
        /// The artifact and branch line the ingest targeted.
        artifact: ArtifactRef,
    },
    /// The commit the checked-out branch names is older than the newest commit
    /// this branch line ingested, on that commit's first-parent line.
    /// Raised before any write. A stopgap until an older commit can slide in
    /// between ingested ones (card
    /// three-axes-the-tickets-git-by-time-decimal-semver-slide-in-2026-11-30):
    /// the last of its tickets 19, 20 and 22 to land removes it.
    #[error(
        "ingest refused: commit {commit} is older than {newest}, the newest commit ingested on branch {branch}. Ingesting an older commit between ingested ones (slide-in) is not built yet; card three-axes-the-tickets-git-by-time-decimal-semver-slide-in-2026-11-30. Nothing was written"
    )]
    OlderCommit {
        /// The commit the checked-out branch names.
        commit: String,
        /// The newest commit ingested on the branch line.
        newest: String,
        /// The branch line.
        branch: String,
    },
    /// Reading the recorded snapshot↔version mappings failed, so whether this
    /// commit is already ingested is unknown — and unknown refuses.
    #[error("read the recorded snapshot-version mappings: {0}")]
    ReadMappings(#[source] StorageError),
    /// Meta-committedness coherence: the artifact's
    /// PERSISTED `latest_version` read at the forward guard is itself NOT
    /// COMMITTED — a working sub-sequence or a negative multiple of
    /// [`Snapshot::SCALE`]. `latest_version` is the committed head; a
    /// non-committed value is a POLLUTED/LEGACY row (only reachable via a raw
    /// out-of-band `upsert_artifact` — the atomic advance refuses working
    /// bands, [`StorageError::ArtifactAdvanceWorkingBand`]). Admitting it
    /// breaks the raw-value forward guard: a stale negative/working head lets
    /// the raw `>` compare pass a same-band committed re-ingest that then
    /// REWRITES rows in place (seed meta `-1`, then a `committed(0)`
    /// re-ingest twice: both `Ok`). Fail-loud rather than
    /// silently trust a corrupt head.
    #[error(
        "ingest rejected: artifact's recorded latest_version {current} is not committed (not a NON-NEGATIVE integer multiple of {scale}; a polluted/legacy head)"
    )]
    NonCommittedMeta {
        /// The non-committed `latest_version` value read from the artifact row.
        current: i64,
        /// The scale factor: a committed snapshot is a non-negative multiple.
        scale: i64,
    },
    /// A walked file failed to build (parse error, builder error).
    #[error(transparent)]
    Build(#[from] RunFileError<LE>),
    /// The accumulated batch failed to apply to storage.
    #[error("apply changeset: {0}")]
    Apply(#[source] StorageError),
    /// The atomic band-monotonic `advance_artifact_latest_version` recording the
    /// artifact's new `latest_version` after a successful apply failed —
    /// e.g. a backend error or a working-band candidate
    /// ([`StorageError::ArtifactAdvanceWorkingBand`]).
    #[error("record artifact metadata: {0}")]
    UpsertArtifact(#[source] StorageError),
    /// Reading the durable checkpoint failed.
    #[error("read ingest checkpoint: {0}")]
    ReadCheckpoint(#[source] StorageError),
    /// Reading the exact pre-candidate graph view used by builder lookups failed.
    #[error("read ingest checkpoint base snapshot: {0}")]
    ReadCheckpointBase(#[source] StorageError),
    /// The atomic candidate transaction or its idempotent replay failed.
    #[error("apply ingest checkpoint candidate: {0}")]
    CheckpointApply(#[source] StorageError),
    /// A changed answer after apply can prevent replay (card d8a7cf05-3dfa-4fda-b09e-9a7cc65ee87d).
    #[error(
        "{source}. To discard the unpublished changes, run this command, then ingest again:\n{remedy}\n"
    )]
    InterruptedConflict {
        /// The digest mismatch that prevents replay.
        source: StorageError,
        /// Command for this candidate only.
        remedy: String,
    },
    /// Publishing the head and exact result receipt failed.
    #[error("finalize ingest checkpoint candidate: {0}")]
    CheckpointFinalize(#[source] StorageError),
    /// Canonical request/write identity construction rejected the payload.
    #[error("construct ingest checkpoint digest: {detail}")]
    CheckpointDigest {
        /// Canonical encoder invariant which rejected the request.
        detail: String,
    },
    /// The ingest-owned seed/result receipt could not be encoded or validated.
    #[error("ingest checkpoint receipt: {detail}")]
    CheckpointReceipt {
        /// Exact version/kind/encoding/report validation failure.
        detail: String,
    },
    /// Unit-test crash seam after the candidate transaction and before finalize.
    #[cfg(test)]
    #[error("test stop after ingest candidate apply and before finalize")]
    TestStopAfterCandidateApply,
    /// A content-embedding runtime was supplied but this storage adapter exposes
    /// no vector capability. Rejected before any candidate work.
    #[error("content embedding configured but storage has no vector capability")]
    EmbeddingCapabilityUnavailable,
    /// Runtime and storage selected different fixed vector widths. Rejected
    /// before filesystem reads, provider calls, or writes.
    #[error(
        "content embedding dimension {runtime} does not match storage vector dimension {storage}"
    )]
    EmbeddingDimensionMismatch {
        /// Width bound into the validated content runtime.
        runtime: NonZeroU32,
        /// Width exposed by the selected storage vector index.
        storage: NonZeroU32,
    },
    /// No content-embedding declaration is present, yet this ingest carries
    /// nodes with embeddable content. EMBEDDINGS REQUIRED is a graph-validity
    /// invariant: publishing eligible content without vectors would mint a graph
    /// vector search cannot reach. The absent declaration is INVALID INPUT — the
    /// caller supplies provider, model and dimension; Hylla chooses none of them.
    ///
    /// Raised after the ChangeSet is built, because eligibility is a property of
    /// the built nodes, and before any node reaches storage, so nothing is
    /// written.
    #[error(
        "ingest rejected: {eligible_nodes} node(s) carry embeddable content but no content-embedding declaration is present; declare an embedding provider, model and dimension"
    )]
    MissingEmbeddingDeclaration {
        /// Nodes reporting [`hylla_model::EmbeddingEligibility::Eligible`] in
        /// the rejected candidate or, when none do, nodes carrying a summary
        /// forward — a summary is always embedded.
        eligible_nodes: usize,
    },
    /// The ingest was declared structural-only AND given a content-embedding
    /// runtime. The two declarations contradict each other, and choosing
    /// either would ingest something the caller did not ask for. Raised before
    /// any read or write.
    #[error(
        "ingest refused: declared structural-only (no embeddings, no summaries) and also given a content-embedding route; declare one or the other"
    )]
    StructuralOnlyWithEmbedding,
    /// A structural-only ingest over a graph whose current nodes carry vectors
    /// or summaries. Publishing it would leave those vectors describing content
    /// the new graph no longer claims, under an artifact labelled as having
    /// none. Raised before any node is written.
    #[error(
        "ingest refused: {nodes} node(s) of the current graph carry embeddings or summaries, so a structural-only ingest cannot replace it; ingest with embeddings, or structural-only under a new artifact or branch"
    )]
    StructuralOnlyOverEmbedded {
        /// Current nodes that carry, or owe, a content or summary vector.
        nodes: usize,
    },
    /// An embedding-stage failure before the candidate applied. Nothing was
    /// written.
    #[error("content embedding failed; nothing was written: {source}")]
    EmbeddingAfterReconcile {
        /// Always empty: ingest never sweeps working rows.
        /// BOXED: inline this variant is the enum's size floor (160 B), which
        /// every `Result<_, IngestError>` in the crate would pay on its Ok path
        /// (`clippy::result_large_err`).
        reconcile: Box<hylla_storage::ReconcileReport>,
        /// Typed embedding stage which failed.
        #[source]
        source: EmbeddingExecutionError,
    },
    /// Resolving git provenance for the snapshot↔commit mapping failed:
    /// shallow clone, non-git dir, or the in-process git read
    /// (gix) failed. Surfaced as a typed cause so a git-provenance failure is
    /// never a silently-wrong ordinal; ingest raises this variant when recording
    /// the mapping / enforcing the dirty-tree guard.
    #[error("resolve git provenance for {repo}: {source}")]
    Git {
        /// The repo root whose provenance could not be resolved.
        repo: Utf8PathBuf,
        #[source]
        source: crate::git::GitError,
    },
    /// The passed [`CancelToken`] was already cancelled when the ingest
    /// started. A storage no-op.
    #[error("ingest cancelled before the batch was applied")]
    Cancelled,
    /// Cancellation observed during the walk, build or embedding stage. No
    /// candidate structural/vector/head state landed.
    #[error("ingest cancelled before the batch was applied; nothing was written")]
    CancelledAfterReconcile {
        /// Always empty: ingest never sweeps working rows.
        reconcile: hylla_storage::ReconcileReport,
    },
    /// The repo's git work tree is DIRTY (uncommitted/untracked changes to
    /// files the ingest does not leave out). A dirty tree matches no commit, so
    /// ingesting it would record a snapshot↔version mapping carrying a HEAD
    /// hash the tree does not match — a provenance lie. No caller can override
    /// it. Raised BEFORE any walk/build/apply, so a rejected ingest is a pure
    /// no-op (no rows, no mapping).
    #[error(
        "ingest rejected: git work tree at {repo} is dirty (uncommitted/untracked changes in {} path(s): {}); commit or remove them, then ingest again",
        paths.len(),
        paths.join(", ")
    )]
    DirtyTree {
        /// The repo root whose work tree is dirty.
        repo: Utf8PathBuf,
        /// Every dirty path, root-relative, in path order.
        paths: Vec<String>,
    },
    /// The work tree is not on the artifact's branch: `HEAD` moved after the
    /// branch was read, or a caller passed another artifact. An ingest records
    /// one branch; reading another's bytes under its name would publish a graph
    /// of work that branch does not hold. Raised before any write.
    #[error(
        "ingest refused: the ingest is for branch `{declared}` but {checked_out} is checked out at {repo}; an ingest is stored under the branch the checkout has checked out, so ingest again"
    )]
    BranchNotCheckedOut {
        /// The repo root that was probed.
        repo: Utf8PathBuf,
        /// The artifact's branch.
        declared: String,
        /// What `HEAD` actually names.
        checked_out: crate::git::CheckedOut,
    },
    /// The checked-out branch's committed tree could not be opened or compared
    /// with the checkout. Raised before any write.
    #[error("ingest refused: read the checked-out branch at {repo}: {source}")]
    Source {
        /// The repo root.
        repo: Utf8PathBuf,
        /// The cause.
        #[source]
        source: crate::source::SourceError,
    },
    /// The artifact holds GDD working rows — an open edit session. See
    /// [`EditSessionOpen`].
    #[error(transparent)]
    EditSessionOpen(EditSessionOpen),
    /// Reading the GDD working-band state to decide the refusal above failed.
    /// Fail-loud: an unknown band state can never be read as "no session", or
    /// the refusal degrades into the sweep it replaces.
    #[error("read working-band state: {0}")]
    ReadWorkingBand(#[source] StorageError),
    /// A walked code language declares a server and none of its candidates
    /// can run. Raised before any write, so a refusal writes nothing.
    #[error(transparent)]
    LanguageServerMissing(#[from] LanguageServerMissing),
    /// A walked code language's server session could not be opened ready
    /// within its declared bounds. Raised before any write, so a refusal
    /// writes nothing; every session started is closed.
    #[error(transparent)]
    LanguageServerSession(#[from] LanguageServerSessionError),
    /// A walked code language has a language server declared and the host
    /// passed no unit declarations for it. The `calls` pass classes each
    /// declaration a server names by those kind rules, so without them it
    /// could only fail once every server had started. Raised before any
    /// server starts and before any write.
    #[error(
        "ingest refused: `{language}` code has a language server declared and the host passed \
         no unit declarations for `{language}`, so no kind rule says which of its declarations \
         the `calls` pass may resolve. Nothing was started or written. The host must load the \
         unit declarations and pass them to the ingest with `with_embedding_units`"
    )]
    UnitDeclarationsMissing {
        /// Parser language name.
        language: String,
    },
    /// A ready server could not answer the call hierarchy of the declared
    /// units, so the graph's `calls` edges cannot be built.
    #[error("build `calls` edges from the language servers: {0}")]
    CallEdges(#[from] CallEdgeError),
    /// An over-size unit could not be split: a `_N` piece id another node
    /// already carries, or one character longer than the declared size.
    /// Raised before the candidate apply, so the refusal writes nothing.
    #[error(transparent)]
    Split(#[from] crate::split::SplitError),
    /// A ready server could not say where a used imported name is defined, so
    /// the graph's `imports` edges cannot be built.
    #[error("build `imports` edges from the language servers: {0}")]
    ImportEdges(#[from] ImportEdgeError),
    /// A ready server could not answer what implements the declared nodes, so
    /// the graph's `implements` edges cannot be built.
    #[error("build `implements` edges from the language servers: {0}")]
    ImplementsEdges(#[from] ImplementsEdgeError),
    /// A ready server could not say where a body-less container declaration's
    /// body is, so the edge grounding its summary cannot be built.
    #[error("build declared-body `references` edges from the language servers: {0}")]
    DeclaredBodyEdges(#[from] DeclaredBodyError),
    /// A ready server could not say where a re-exported name is defined, so
    /// the edge grounding the re-exporter's summary cannot be built.
    #[error("build `re-exports` edges from the language servers: {0}")]
    ReExportEdges(#[from] ReExportError),
    /// The lockfile build-surface walk failed (an unreadable lockfile, or two
    /// lockfiles giving one identity different content). Fail-loud: a
    /// swallowed lockfile error would silently drop the within-corpus
    /// `deps.Package`/`depends_on` graph the cross-surface JOIN +
    /// `trace-dependencies` skill read back. A lockfile its reader refuses
    /// does not fail the walk; its report carries the warning.
    #[error("lockfile surface for {repo}: {source}")]
    LockfileSurface {
        /// The repo root whose lockfile surface failed.
        repo: Utf8PathBuf,
        // Boxed: a cold error path, kept out of the size of `IngestError` and
        // of every `Result` that returns it.
        #[source]
        source: Box<LockfileError>,
    },
    /// The GitHub Actions build-surface walk failed (unreadable
    /// `.github/workflows` dir/file). Fail-loud: a swallowed error would drop
    /// the `ci.Workflow` nodes the `deps/ci-workflow-exposure` JOIN keys on.
    #[error("gh-actions surface for {repo}: {source}")]
    GhActionsSurface {
        /// The repo root whose workflow surface failed.
        repo: Utf8PathBuf,
        #[source]
        source: GhActionsError,
    },
}

/// Content-embedding failures, which occur before the candidate applies.
///
/// Kept nested under [`IngestError::EmbeddingAfterReconcile`] so every caller
/// receives the typed cause.
#[derive(Debug, Error)]
pub enum EmbeddingExecutionError {
    /// Deterministic planning rejected the assembled nodes.
    #[error("plan content embeddings: {0}")]
    Plan(#[source] Box<EmbeddingPlanError>),
    /// Exact locator-backed source resolution failed.
    #[error("resolve content embedding inputs: {0}")]
    Resolve(#[source] Box<EmbeddingResolveError>),
    /// The local counter found over-cap content before any provider call.
    #[error("preflight content embedding inputs: {0}")]
    Preflight(#[source] Box<EmbeddingLowerError>),
    /// The guarded provider failed with a batch-fatal error.
    #[error("embed content inputs: {0}")]
    Provider(#[source] Box<hylla_llm::LlmError>),
    /// Guarded outcomes could not form one terminal persistence batch.
    #[error("lower content embedding outcomes: {0}")]
    Lower(#[source] Box<EmbeddingLowerError>),
    /// The vector adapter rejected the exact terminal outcome batch.
    #[error("apply content embedding outcomes: {0}")]
    Apply(#[source] StorageError),
    /// Actual preparation and persistence counts could not form an honest wire
    /// report. The artifact head is not advanced when this occurs.
    #[error("project content embedding report: {0}")]
    Report(#[source] Box<EmbeddingRunReportError>),
}

/// Non-identity knobs of one `ingest_inner` run — the exact axes the public
/// `ingest*` entry points differ on. Grouped so the internal seam keeps ONE
/// signature; every field is explicit at each call site (no `Default`) so a new
/// axis fails to compile rather than silently taking a default nobody chose.
struct IngestRunOptions<'a> {
    /// Cooperative abort; checked at the start and again before apply.
    cancel: &'a CancelToken,
    /// bage-file build fan-out bound; clamped to at least 1. `1` = the forced
    /// serial baseline the parallel-vs-serial equivalence test drives.
    concurrency: usize,
    /// Typed snapshot↔release publication intent; `None` = publish no mapping.
    publication_mapping: Option<SnapshotVersion>,
    /// Caller-owned idempotency dimension folded into the request digest —
    /// distinct from, and never a substitute for, `publication_mapping`.
    operation_identity: Option<&'a [u8]>,
    request_trace: Option<&'a crate::lsp::trace::TraceDeclaration>,
}

fn finish_trace_outcome<T, E: std::error::Error + Send + Sync + 'static>(
    outcome: Result<T, IngestError<E>>,
    trace: Result<(), crate::lsp::trace::TraceError>,
) -> Result<T, IngestError<E>> {
    match (outcome, trace) {
        (Err(primary), Err(trace)) => Err(IngestError::IngestAndRequestTrace {
            primary: Box::new(primary),
            trace,
        }),
        (Err(primary), Ok(())) => Err(primary),
        (Ok(_), Err(trace)) => Err(IngestError::RequestTrace(trace)),
        (Ok(value), Ok(())) => Ok(value),
    }
}

/// The kind a lockfile counts as for an artifact type's `covers` list.
pub const SURFACE_LOCKFILE: &str = "lockfile";
/// The kind a root `.github/workflows` file counts as.
pub const SURFACE_WORKFLOW: &str = "github-actions";

/// The build-surface walks one ingest made, before any write.
struct WalkedSurfaces {
    lockfile: crate::surfaces::lockfile::LockfileSurface,
    workflows: BuildOutput,
    /// Each surviving surface FILE and the kind it counts as.
    kinds: Vec<(Utf8PathBuf, &'static str)>,
}

/// Every node of `scope` at `at` — open now when `None` — read from
/// `storage` through the storage PORT, so any backend serves: the base an
/// ingest compares its candidate against.
///
/// # Errors
/// The store's own read failure.
async fn read_base_nodes<S: Storage + ?Sized>(
    storage: &S,
    scope: &Scope,
    at: Option<Snapshot>,
) -> Result<HashMap<NodeId, Node>, StorageError> {
    let mut nodes = HashMap::new();
    let mut rows = storage.nodes(NodeQuery {
        scope: Some(scope.clone()),
        snapshot: at.map(SnapshotPredicate::at),
        ..Default::default()
    });
    while let Some(node) = rows.next().await {
        let node = node?;
        nodes.insert(node.core.id.clone(), node);
    }
    Ok(nodes)
}

/// Walks a repo, routes+builds every surviving file, and performs the ordered
/// structural/embedding/head persistence sequence — the crate's top-level
/// ingest entry point. `storage`/`blobs`/`parser` are held behind `Arc` so the
/// bage-file build fan-out can share them across `JoinSet` workers without
/// cloning the underlying backend.
pub struct IngestPipeline<S, L, B>
where
    S: Storage + ?Sized,
    L: DocLoader,
    B: BlobStore,
{
    storage: Arc<S>,
    corpus_file: Option<Utf8PathBuf>,
    doc_loader: Option<Arc<L>>,
    blobs: Arc<B>,
    parser: Arc<FileParser>,
    content_embedding: Option<ContentEmbeddingRuntime>,
    language_servers: LanguageServers,
    language_containers: LanguageContainers,
    session_pool: Arc<LspSessionPool>,
    embedding_units: EmbeddingUnits,
    /// The attaching kinds the host declared apart from its unit declaration;
    /// `None` takes the ones `embedding_units` declares.
    attaching: Option<crate::parser::Attaching>,
    plan_gate: Option<Arc<dyn PlanGate>>,
    call_ignore: CallIgnore,
    artifact_type: Option<ArtifactTypeCover>,
    skip_list: SkipList,
    structural_only: bool,
    /// The size this ingest cuts content at when its embedding runtime carries
    /// none: the setting `ingest.split.max_chars`, or the call's own size.
    split_chars: std::num::NonZeroUsize,
    /// Test-only: every language-server pass asks about every file. See
    /// [`Self::with_every_pass_in_full`].
    #[cfg(feature = "test-doubles")]
    every_pass_in_full: bool,
    #[cfg(test)]
    stop_after_candidate_apply_once: AtomicBool,
    #[cfg(test)]
    test_injection: std::sync::Mutex<TestInjectionSlot>,
    /// Test-only: set once a server start has ended, so a test waits for it
    /// with no polling.
    #[cfg(test)]
    server_start_ended: tokio::sync::watch::Sender<bool>,
}

/// Where an armed test injection runs inside one ingest.
#[cfg(test)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TestInjectAt {
    /// Right after the up-front working-band check passes.
    AfterWorkingBandCheck,
    /// After every read the candidate is built from, just before it applies.
    BeforeCandidateApply,
    /// Once the walk's server plan is decided and its start, if any, spawned.
    BesideServerStart,
    /// After every parse worker ended, before the parse phase closes.
    ParseEnded,
}

#[cfg(test)]
type TestInjection = Box<dyn FnOnce() -> futures::future::BoxFuture<'static, ()> + Send>;

#[cfg(test)]
#[derive(Default)]
struct TestInjectionSlot {
    armed: Option<(TestInjectAt, TestInjection)>,
    fired: bool,
}

impl<S, L, B> IngestPipeline<S, L, B>
where
    S: Storage + ?Sized,
    L: DocLoader,
    B: BlobStore,
{
    /// Builds a pipeline over `storage`, an optional `doc_loader` (`None`
    /// refuses an ingest whose walk holds a `Route::Doc` file, naming the
    /// setting that binds a reader), and `blobs` (used by the doc pipeline
    /// only; harmless to supply even for a code-only ingest).
    pub fn new(storage: S, doc_loader: Option<L>, blobs: B) -> Self
    where
        S: Sized,
    {
        Self::from_shared(Arc::new(storage), doc_loader, blobs)
    }

    /// Builds a pipeline over an already-shared storage adapter.
    ///
    /// Unlike [`Self::new`], this accepts `Arc<dyn Storage>` without wrapping
    /// the `Arc` as the adapter itself. Existing concrete callers keep using
    /// `new`; object-safe hosts such as the FE API use this constructor.
    pub fn from_shared(storage: Arc<S>, doc_loader: Option<L>, blobs: B) -> Self {
        Self {
            storage,
            corpus_file: None,
            doc_loader: doc_loader.map(Arc::new),
            blobs: Arc::new(blobs),
            parser: Arc::new(FileParser::new()),
            content_embedding: None,
            language_servers: LanguageServers::default(),
            language_containers: LanguageContainers::default(),
            session_pool: LspSessionPool::new(),
            embedding_units: EmbeddingUnits::default(),
            attaching: None,
            plan_gate: None,
            call_ignore: CallIgnore::none(),
            artifact_type: None,
            skip_list: SkipList::shipped(),
            structural_only: false,
            split_chars: crate::content_runtime::shipped_split_chars(),
            #[cfg(feature = "test-doubles")]
            every_pass_in_full: false,
            #[cfg(test)]
            stop_after_candidate_apply_once: AtomicBool::new(false),
            #[cfg(test)]
            test_injection: std::sync::Mutex::default(),
            #[cfg(test)]
            server_start_ended: tokio::sync::watch::Sender::new(false),
        }
    }

    /// Include path-free file identities and lengths in the local ingest log.
    #[must_use]
    pub fn with_corpus_file_log(mut self, corpus: &hylla_config::ResolvedPath) -> Self {
        if corpus.provenance != hylla_config::PathProvenance::Memory {
            self.corpus_file = Some(corpus.path.clone());
        }
        self
    }

    /// Declares this ingest STRUCTURAL-ONLY: nodes and
    /// edges only, no content embedding and no summary. Eligible content that
    /// would otherwise refuse for want of an embedding declaration is published
    /// vector-less, and every node it writes, plus the artifact's metadata,
    /// carries the `structural_only` label so no reader takes the graph for an
    /// embedded one.
    ///
    /// Refused at ingest time alongside [`Self::with_content_embedding`], and
    /// over a graph whose nodes already carry vectors or summaries.
    #[must_use]
    pub fn with_structural_only(mut self) -> Self {
        self.structural_only = true;
        self
    }

    /// Test-only: every language-server pass of an ingest again asks about
    /// every file, as a first ingest does, and takes no edge from the prior
    /// graph. The parity test ingests with and without it and compares every
    /// edge. Every pass runs in full today, so it changes nothing yet.
    ///
    /// Behind the `test-doubles` feature, which only dev-dependencies turn on
    /// (`xtask test-doubles-guard` refuses any other edge): no command,
    /// setting or tool can reach it.
    #[cfg(feature = "test-doubles")]
    #[must_use]
    pub fn with_every_pass_in_full(mut self) -> Self {
        self.every_pass_in_full = true;
        self
    }

    /// Whether [`Self::with_every_pass_in_full`] was called on this pipeline.
    #[cfg(feature = "test-doubles")]
    #[must_use]
    pub fn runs_every_pass_in_full(&self) -> bool {
        self.every_pass_in_full
    }

    /// The call's own ignore list, beyond `.gitignore`. It governs every file
    /// this ingest reads, the build-surface files included.
    #[must_use]
    pub fn with_call_ignore(mut self, ignore: CallIgnore) -> Self {
        self.call_ignore = ignore;
        self
    }

    /// The artifact type this ingest declared. Every kind the walk finds must
    /// be one it covers, or the ingest refuses before any write.
    #[must_use]
    pub fn with_artifact_type(mut self, artifact_type: ArtifactTypeCover) -> Self {
        self.artifact_type = Some(artifact_type);
        self
    }

    /// The caller's declared skip list (the `ingest.skip` settings row over the
    /// shipped definition). Without this call the shipped definition applies;
    /// either way the report names the list and every file it dropped.
    #[must_use]
    pub fn with_skip_list(mut self, skip_list: SkipList) -> Self {
        self.skip_list = skip_list;
        self
    }

    /// The host's check on what this ingest will produce, run after the walk
    /// and before the first write. The plan it sees is built from THIS
    /// pipeline's unit rules and containers, so the gate judges the same
    /// declarations the builders use.
    #[must_use]
    pub fn with_plan_gate(mut self, gate: Arc<dyn PlanGate>) -> Self {
        self.plan_gate = Some(gate);
        self
    }

    /// The pool this pipeline's ingests lease language-server sessions from.
    /// A host that shares one pool across the pipelines it builds keeps a
    /// branch's servers warm between ingests; without this call the pool
    /// lives as long as this pipeline.
    #[must_use]
    pub fn with_session_pool(mut self, pool: Arc<LspSessionPool>) -> Self {
        self.session_pool = pool;
        self
    }

    /// The caller's per-language unit declaration. With content embedding
    /// enabled, only parser nodes whose kind it declares `unit` get a content
    /// vector, and a parser kind it does not classify fails the ingest before
    /// any provider call; without this call nothing is declared. Its attaching
    /// kinds decide which blocks are part of their items, unless
    /// [`Self::with_attaching`] declared them apart.
    #[must_use]
    pub fn with_embedding_units(mut self, units: EmbeddingUnits) -> Self {
        self.embedding_units = units;
        self.rebuild_parser()
    }

    /// The attaching kinds this ingest cuts items by, apart from the unit
    /// declaration: a host that holds no settings.db declares no units but
    /// still cuts items by the shipped kinds, as the GDD re-parse of the same
    /// store does. Without this call the unit declaration's kinds apply.
    #[must_use]
    pub fn with_attaching(mut self, attaching: crate::parser::Attaching) -> Self {
        self.attaching = Some(attaching);
        self.rebuild_parser()
    }

    /// Rebuilds the parser on the attaching kinds now declared, whichever of
    /// [`Self::with_embedding_units`] and [`Self::with_attaching`] came last.
    fn rebuild_parser(mut self) -> Self {
        let attaching = self
            .attaching
            .clone()
            .unwrap_or_else(|| self.embedding_units.attaching());
        self.parser = Arc::new(FileParser::with_attaching(attaching));
        self
    }

    /// The caller's server declarations. Every walked language declared here
    /// must have a runnable candidate or the ingest refuses before any write;
    /// without this call no language declares a server.
    #[must_use]
    pub fn with_language_servers(mut self, servers: LanguageServers) -> Self {
        self.language_servers = servers;
        self
    }

    /// The caller's per-language declaration of the container ABOVE the file —
    /// a Go package is a directory. A language absent here forms no container
    /// and its files hang from the artifact, which is an honest gap rather
    /// than another language's grouping borrowed.
    #[must_use]
    pub fn with_language_containers(mut self, containers: LanguageContainers) -> Self {
        self.language_containers = containers;
        self
    }

    /// Enables the validated content-embedding stage while preserving
    /// [`Self::new`] as the vectorless constructor used by existing callers.
    #[must_use]
    pub fn with_content_embedding(mut self, runtime: ContentEmbeddingRuntime) -> Self {
        self.content_embedding = Some(runtime);
        self
    }

    /// The size this ingest cuts content at, resolved by
    /// [`crate::resolve_ingest_split_size`] from the same setting for every
    /// ingest, embedded or structure-only, so a file's nodes are the same
    /// either way. Without this call the shipped definition applies.
    ///
    /// An embedding runtime that carries its own size, checked against its
    /// model's cap, cuts at that size instead.
    #[must_use]
    pub fn with_split_size(mut self, chars: std::num::NonZeroUsize) -> Self {
        self.split_chars = chars;
        self
    }

    /// The size this ingest cuts content at: the embedding runtime's when it
    /// carries one, else [`Self::with_split_size`]'s. A piece still over an
    /// embedding model's cap meets that model's declared fallback.
    fn split_size(&self) -> crate::split::SplitSize {
        self.content_embedding
            .as_ref()
            .and_then(ContentEmbeddingRuntime::split_size)
            .unwrap_or_else(|| crate::split::SplitSize::declared(self.split_chars))
    }

    /// The rule this ingest cuts under: the declared type's splitter. A
    /// pipeline with no declared type — no host builds one — cuts under the
    /// line rule, so the `_N` pieces and page chunks an existing corpus holds
    /// keep their ids.
    fn splitter(&self) -> hylla_model::Splitter {
        self.artifact_type
            .as_ref()
            .map_or(hylla_model::Splitter::Lines, |cover| cover.split.splitter)
    }

    /// The two build-surface walks, under the call's ignore list, and the
    /// kind each surviving surface file counts as for the type check.
    fn walk_surfaces(
        &self,
        repo: &Utf8Path,
        source: &SourceTree,
        artifact: &ArtifactRef,
        version: Snapshot,
    ) -> Result<WalkedSurfaces, IngestError<L::Error>> {
        let ignore = &self.call_ignore;
        let lockfile = LockfileWalker
            .walk_surface_source_ignoring(source, artifact, version, &self.skip_list, ignore)
            .map_err(|source| IngestError::LockfileSurface {
                repo: repo.to_owned(),
                source: Box::new(source),
            })?;
        let mut workflows = GhActionsWalker
            .walk_source(source, artifact, version)
            .map_err(|source| IngestError::GhActionsSurface {
                repo: repo.to_owned(),
                source,
            })?;
        // One node per file and no edges, so dropping an ignored file's node
        // drops the file.
        workflows.nodes.retain(|node: &Node| {
            node.core
                .locator
                .as_ref()
                .is_none_or(|l| !ignore.ignores(&l.file_path))
        });

        let mut kinds = Vec::new();
        for (nodes, kind) in [
            (&lockfile.output.nodes, SURFACE_LOCKFILE),
            (&workflows.nodes, SURFACE_WORKFLOW),
        ] {
            for node in nodes {
                let is_file = match kind {
                    SURFACE_LOCKFILE => node.core.kind.starts_with("build.Lockfile."),
                    _ => true,
                };
                if let (true, Some(locator)) = (is_file, node.core.locator.as_ref()) {
                    kinds.push((locator.file_path.clone(), kind));
                }
            }
        }
        Ok(WalkedSurfaces {
            lockfile,
            workflows,
            kinds,
        })
    }

    #[cfg(test)]
    fn arm_test_stop_after_candidate_apply(&self) {
        self.stop_after_candidate_apply_once
            .store(true, Ordering::Release);
    }

    /// Runs `injection` once, at `at`, inside the next ingest.
    #[cfg(test)]
    fn arm_test_injection(&self, at: TestInjectAt, injection: TestInjection) {
        let mut slot = self.test_injection.lock().expect("injection slot");
        slot.armed = Some((at, injection));
        slot.fired = false;
    }

    #[cfg(test)]
    fn test_injection_fired(&self) -> bool {
        self.test_injection.lock().expect("injection slot").fired
    }

    #[cfg(test)]
    async fn run_test_injection(&self, at: TestInjectAt) {
        let injection = {
            let mut slot = self.test_injection.lock().expect("injection slot");
            match slot.armed.take() {
                Some((armed_at, injection)) if armed_at == at => {
                    slot.fired = true;
                    Some(injection)
                }
                other => {
                    slot.armed = other;
                    None
                }
            }
        };
        if let Some(injection) = injection {
            injection().await;
        }
    }

    /// Ingests `repo` at `artifact`/`version` with [`default_concurrency`]
    /// and no cancellation — the common entry point.
    ///
    /// # Errors
    /// See [`IngestError`]'s variants — in particular
    /// [`IngestError::NotForward`], raised when `version` is not strictly
    /// forward of the artifact's currently-recorded version, checked BEFORE
    /// any walking/building/writing.
    pub async fn ingest(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        self.ingest_with_cancel(repo, artifact, version, &CancelToken::new())
            .await
    }

    /// Ingests `repo` at `artifact`/`version`, aborting cooperatively if
    /// `cancel` is (or becomes) cancelled. A cancelled run never reaches the
    /// candidate structural apply.
    ///
    /// # Errors
    /// See [`IngestError`] — adds the early [`IngestError::Cancelled`] and the
    /// later [`IngestError::CancelledAfterReconcile`] shapes.
    pub async fn ingest_with_cancel(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
        cancel: &CancelToken,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        self.ingest_inner(
            repo,
            artifact,
            version,
            IngestRunOptions {
                cancel,
                concurrency: default_concurrency(),
                publication_mapping: None,
                operation_identity: None,
                request_trace: None,
            },
        )
        .await
    }

    /// Ingests with an additional stable operation identity bound into the
    /// durable logical request digest.
    ///
    /// This remains a generic surface-owned idempotency dimension distinct from
    /// the typed publication mapping. Release publication authority must use
    /// [`Self::ingest_with_publication`], never opaque identity bytes.
    pub async fn ingest_with_operation_identity(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
        operation_identity: &[u8],
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        self.ingest_inner(
            repo,
            artifact,
            version,
            IngestRunOptions {
                cancel: &CancelToken::new(),
                concurrency: default_concurrency(),
                publication_mapping: None,
                operation_identity: Some(operation_identity),
                request_trace: None,
            },
        )
        .await
    }

    /// Ingests code with an exact optional snapshot↔release publication intent.
    ///
    /// The same typed value is bound directly into the logical request digest,
    /// retained by candidate application, and carried into finalization. FE
    /// callers pass `Some(mapping)`; `None` remains explicit for recovery
    /// surfaces that intentionally publish no mapping.
    ///
    /// # Errors
    /// [`IngestError::PublicationSnapshotMismatch`] is returned before any
    /// storage, provider, or blob effect when the mapping targets a snapshot
    /// other than `version`.
    pub async fn ingest_with_publication(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
        publication_mapping: Option<SnapshotVersion>,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        self.ingest_inner(
            repo,
            artifact,
            version,
            IngestRunOptions {
                cancel: &CancelToken::new(),
                concurrency: default_concurrency(),
                publication_mapping,
                operation_identity: None,
                request_trace: None,
            },
        )
        .await
    }

    /// Ingests with a caller-owned request trace destination and channel bound.
    ///
    /// # Errors
    /// Trace open, saturation and persistence errors refuse publication.
    pub async fn ingest_with_publication_and_trace(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
        publication_mapping: Option<SnapshotVersion>,
        request_trace: Option<&crate::lsp::trace::TraceDeclaration>,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        self.ingest_inner(
            repo,
            artifact,
            version,
            IngestRunOptions {
                cancel: &CancelToken::new(),
                concurrency: default_concurrency(),
                publication_mapping,
                operation_identity: None,
                request_trace,
            },
        )
        .await
    }

    /// The full ingest. Identity (`repo`/`artifact`/`version`) stays positional;
    /// every knob the public entry points vary travels in [`IngestRunOptions`]
    /// so each caller spells out the whole knob set (adding one breaks every
    /// site loudly rather than silently defaulting).
    ///
    /// Holds the ingest's language-server lease: whatever the outcome, the
    /// sessions go back to the pool under the declared policy before this
    /// returns — a failed ingest does not make a ready server unfit.
    async fn ingest_inner(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
        options: IngestRunOptions<'_>,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        let timings = Timings {
            corpus_file: self.corpus_file.clone(),
            ..Timings::default()
        };
        timings.log_files("entry");
        let request_trace_path = options.request_trace.map(|declared| declared.path.clone());
        let mut trace = crate::lsp::trace::RunTrace::open(None)?;
        let mut lease = None;
        let mut left_out = LeftOut::default();
        let outcome = self
            .ingest_in_sessions(
                repo,
                artifact.clone(),
                version,
                options,
                &mut lease,
                &mut left_out,
                &timings,
                &mut trace,
            )
            .await;
        if let Some(lease) = lease {
            let failures = if outcome
                .as_ref()
                .err()
                .is_some_and(|error| error.missing_server_executable().is_some())
            {
                lease.discard().await
            } else {
                lease.release().await
            };
            warn_close_failures(failures);
        }
        let trace_outcome = trace.finish().await;
        timings.log(&artifact, outcome.is_ok() && trace_outcome.is_ok());
        let outcome = finish_trace_outcome(outcome, trace_outcome);
        outcome.map(|mut report| {
            report.request_trace_path = request_trace_path;
            report.ignore_patterns = self.call_ignore.patterns().to_vec();
            report.files_ignored_by_call = left_out.ignored_by_call;
            report.not_read = left_out.not_read;
            report.plain_text = left_out.plain_text;
            report.structural_only = self
                .structural_only
                .then(crate::report::StructuralOnlyReport::new);
            report
        })
    }

    /// The servers the walk's files need and what their sessions declare.
    /// It reads only the walk, so it is decided before the parse.
    ///
    /// # Errors
    /// A missing server, a file no server could load, and an undeclared
    /// session bound, workspace root or pool policy.
    fn server_plan(
        &self,
        repo: &Utf8Path,
        artifact: &ArtifactRef,
        walked: &[WalkedFile],
        source: &SourceTree,
    ) -> Result<ServerPlan, IngestError<L::Error>> {
        let detected = lsp_detect::detect(
            walked.iter().filter_map(|file| match file.route {
                Route::Bage(lang) => Some(lang.name()),
                Route::Doc | Route::PlainText | Route::Jsonl | Route::EnvTemplate => None,
            }),
            &self.language_servers,
        )?;
        let unserved = lsp_detect::unserved_layout(
            walked.iter().filter_map(|file| match file.route {
                Route::Bage(lang) => Some((lang.name(), file.path.as_path())),
                Route::Doc | Route::PlainText | Route::Jsonl | Route::EnvTemplate => None,
            }),
            &detected,
            &self.language_servers,
            source.is_committed_tree(),
            |path| source.has_file(path),
        );
        if let Some(refused) = crate::unparseable::Refused::of(None, None, unserved) {
            return Err(refused_error(refused));
        }
        let project_dirs = lsp_detect::project_dirs(
            walked.iter().filter_map(|file| match file.route {
                Route::Bage(lang) => Some((lang.name(), file.path.as_path())),
                Route::Doc | Route::PlainText | Route::Jsonl | Route::EnvTemplate => None,
            }),
            &detected,
            &self.language_servers,
            |path| source.has_file(path),
        );
        // Every declaration a server session needs is checked before the first
        // write and the first spawn, so an ingest that cannot start its servers
        // refuses having changed nothing.
        let session = match detected.first() {
            None => None,
            Some(first) => {
                let bounds = self.language_servers.session_bounds().ok_or_else(|| {
                    LanguageServerSessionError::BoundsUndeclared {
                        language: first.language.clone(),
                    }
                })?;
                let workspace_root = self.language_servers.workspace_root().ok_or_else(|| {
                    LanguageServerSessionError::WorkspaceRootUndeclared {
                        language: first.language.clone(),
                    }
                })?;
                let policy = self.language_servers.session_pool_policy().ok_or_else(|| {
                    LanguageServerSessionError::PoolPolicyUndeclared {
                        language: first.language.clone(),
                    }
                })?;
                // The `calls` pass classes what each server names by its
                // language's kind rules; a served language with none would fail
                // there only after every server had started.
                if let Some(unruled) = detected
                    .iter()
                    .find(|served| self.embedding_units.language(&served.language).is_none())
                {
                    return Err(IngestError::UnitDeclarationsMissing {
                        language: unruled.language.clone(),
                    });
                }
                let source_root = std::fs::canonicalize(repo)
                    .map_err(|e| e.to_string())
                    .and_then(|p| {
                        Utf8PathBuf::from_path_buf(p).map_err(|p| format!("non-UTF-8 {p:?}"))
                    })
                    .map_err(|cause| LanguageServerSessionError::Root {
                        root: repo.to_owned(),
                        cause,
                    })?;
                Some(ServerSession {
                    key: SessionKey {
                        artifact: artifact.clone(),
                        source_root,
                    },
                    workspace_root: workspace_root.to_owned(),
                    bounds: bounds.clone(),
                    policy,
                })
            }
        };
        Ok(ServerPlan {
            detected,
            projects: project_dirs,
            session,
        })
    }

    /// Runs the ingest while its language servers start beside it. Every exit
    /// joins a start that was begun, so its lease reaches `lease` and goes
    /// back to the pool, and the error reported is the one the ingest met
    /// first, never the start's.
    #[allow(clippy::too_many_arguments)]
    async fn ingest_in_sessions(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
        options: IngestRunOptions<'_>,
        lease: &mut Option<SessionLease>,
        left_out: &mut LeftOut,
        timings: &Timings,
        trace: &mut crate::lsp::trace::RunTrace,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        let mut start = None;
        let outcome = self
            .ingest_beside_server_start(
                repo,
                artifact.clone(),
                version,
                options,
                lease,
                left_out,
                timings,
                trace,
                &mut start,
            )
            .await;
        if let Some(start) = start
            && let Some(started) = start.settle(timings, &artifact).await
        {
            *lease = Some(started);
        }
        outcome
    }

    #[allow(clippy::too_many_arguments)]
    async fn ingest_beside_server_start(
        &self,
        repo: &Utf8Path,
        artifact: ArtifactRef,
        version: Snapshot,
        options: IngestRunOptions<'_>,
        lease: &mut Option<SessionLease>,
        left_out: &mut LeftOut,
        timings: &Timings,
        trace: &mut crate::lsp::trace::RunTrace,
        start: &mut Option<ServerStart>,
    ) -> Result<IngestReport, IngestError<L::Error>>
    where
        S: 'static,
    {
        let IngestRunOptions {
            cancel,
            concurrency,
            publication_mapping,
            operation_identity,
            request_trace,
        } = options;
        if self.structural_only && self.content_embedding.is_some() {
            return Err(IngestError::StructuralOnlyWithEmbedding);
        }
        // A pure declaration check, so it costs no walk and precedes every
        // write: the type and this ingest's split must name one size.
        if let Some(cover) = &self.artifact_type {
            cover.check_split(self.split_size())?;
        }
        if let Some(mapping) = publication_mapping.as_ref()
            && mapping.snapshot != version
        {
            return Err(IngestError::PublicationSnapshotMismatch {
                candidate: version.value(),
                mapping_snapshot: mapping.snapshot.value(),
            });
        }
        if cancel.is_cancelled() {
            return Err(IngestError::Cancelled);
        }

        // Validate snapshot
        // COMMITTEDNESS UP FRONT. `Storage::apply` ALREADY refuses a
        // WORKING-band write (`reject_working_band`, pre-txn at apply.rs), so
        // this guard is NOT the thing that prevents rows landing on the working
        // path — that would be a false narrative. What the up-front guard buys,
        // and `apply` does NOT provide:
        //   (a) a TYPED `IngestError::NonCommittedSnapshot` AT the ingest
        //       boundary, not a generic `StorageError` surfacing later out of
        //       apply's reject.
        //   (b) a rejected ingest spends no walk, parse or server spawn.
        //   (c) closes the raw sub-SCALE / negative silent-no-advance shape.
        //       For a NEGATIVE multiple of SCALE `apply` gives NO protection at
        //       all (`reject_working_band` only tests `is_working`, which is
        //       FALSE for `-SCALE`): admitted, it would write rows then
        //       band-truncate at the head-advance leg and silently fail to move
        //       the head, leaving a same-snapshot re-ingest free to rewrite in
        //       place. Hence the guard rejects `is_working()` OR `value < 0`
        //       (both = non-committed); on a committed value raw ≡ band compare,
        //       keeping the raw-value forward guard below coherent.
        if version.is_working() || version.value() < 0 {
            return Err(IngestError::NonCommittedSnapshot {
                attempted: version.value(),
                scale: Snapshot::SCALE,
            });
        }

        // Ahead of the git probes, which open the root, and the walk, which
        // reads it. A root that cannot be stat'ed falls through to them and
        // fails there, loudly.
        if std::fs::metadata(repo).is_ok_and(|meta| !meta.is_dir()) {
            return Err(IngestError::RootNotADirectory {
                repo: repo.to_owned(),
            });
        }

        // The branch and dirty checks and the read of every committed blob.
        let source_phase = PhaseClock::start(timings, &artifact, "source");
        // Another branch's tree is never the declared branch's work. A non-git
        // root carries no branch and is admitted, exactly as the dirty check
        // admits it.
        let git_root = match crate::git::checked_out_branch(repo) {
            Ok(checked_out) if checked_out.is_branch(&artifact.branch) => true,
            Ok(checked_out) => {
                return Err(IngestError::BranchNotCheckedOut {
                    repo: repo.to_owned(),
                    declared: artifact.branch.to_string(),
                    checked_out,
                });
            }
            Err(crate::git::GitError::NotAGitRepo { .. }) => false,
            Err(source) => {
                return Err(IngestError::Git {
                    repo: repo.to_owned(),
                    source,
                });
            }
        };

        // Only the committed `.hylla/ingest-ignore` blob is read here, so a refused
        // ingest reads no other blob. Rules that cannot be read leave the
        // dirty check with none, and `SourceTree::open` below reports why.
        let committed_ignore = SourceTree::committed_ignore(repo, &artifact.branch).ok();
        // A dirty git work tree matches no commit, so ingesting it would record
        // a provenance-lying mapping: it is always refused. A path the ingest
        // leaves out (the call's ignore list, the branch's committed
        // `.hylla/ingest-ignore`) never reaches the graph, so it is not counted. Checked BEFORE the
        // forward guard and the walk so a rejected ingest is a pure no-op. A
        // non-git root has no dirtiness notion (`NotAGitRepo`) and is admitted;
        // any OTHER git error is fail-loud (never silently treated as clean).
        let ignored_by_ingest = |path: &Utf8Path, is_dir: bool| {
            self.call_ignore.ignores_entry(path, is_dir)
                || committed_ignore
                    .as_ref()
                    .is_some_and(|rules| rules.ignores_path(path, is_dir))
        };
        match crate::git::dirty_paths_except(repo, &ignored_by_ingest) {
            Ok(paths) if !paths.is_empty() => {
                return Err(IngestError::DirtyTree {
                    repo: repo.to_owned(),
                    paths,
                });
            }
            Ok(_) => {}
            Err(crate::git::GitError::NotAGitRepo { .. }) => {}
            Err(source) => {
                return Err(IngestError::Git {
                    repo: repo.to_owned(),
                    source,
                });
            }
        }

        let source_error = |source| IngestError::Source {
            repo: repo.to_owned(),
            source,
        };
        // Disk edits are not compared: ingest and its servers both read the
        // checked-out branch's objects, so nothing on disk reaches the graph.
        let source = Arc::new(SourceTree::open(repo, &artifact.branch).map_err(source_error)?);
        source_phase.finish(source.tracked_files().map_or(0, Iterator::count));

        let head = match self.storage.get_artifact(&artifact).await {
            Ok(meta) => {
                // The persisted head MUST be committed for the
                // raw-value forward guard to be coherent. A polluted/legacy
                // non-committed `latest_version` (working sub-seq or negative
                // multiple — only reachable via a raw out-of-band
                // `upsert_artifact`) would let the `>` compare admit a
                // same-band committed re-ingest that then rewrites rows in
                // place. Fail-loud, never silently trust it.
                let head = meta.latest_version;
                if head.is_working() || head.value() < 0 {
                    return Err(IngestError::NonCommittedMeta {
                        current: head.value(),
                        scale: Snapshot::SCALE,
                    });
                }
                Some(head)
            }
            Err(StorageError::ArtifactNotFound(_)) => None,
            Err(other) => return Err(IngestError::ReadArtifact(other)),
        };
        let checkpoint = self
            .storage
            .ingest_checkpoint(&artifact)
            .await
            .map_err(IngestError::ReadCheckpoint)?;
        let same_candidate_checkpoint = checkpoint
            .as_ref()
            .filter(|checkpoint| checkpoint.candidate_snapshot == version);
        let request_base = same_candidate_checkpoint
            .map(|checkpoint| checkpoint.base_snapshot)
            .unwrap_or(head);

        if let Some(active) = checkpoint.as_ref()
            && active.state == IngestCheckpointState::Applied
            && active.candidate_snapshot != version
        {
            return Err(IngestError::CheckpointApply(
                StorageError::IngestInProgress {
                    artifact: artifact.clone(),
                    active_candidate: active.candidate_snapshot.value(),
                    requested_candidate: version.value(),
                },
            ));
        }
        if let Some(current) = head {
            let finalized_recovery = current == version
                && same_candidate_checkpoint
                    .is_some_and(|checkpoint| checkpoint.state == IngestCheckpointState::Finalized);
            if version.value() < current.value() || (version == current && !finalized_recovery) {
                return Err(IngestError::NotForward {
                    attempted: version.value(),
                    current: current.value(),
                });
            }
        }

        // Finalize records the mapping only after the candidate rows land, and
        // the commit hash is injective per artifact+branch: a hash already held
        // by another snapshot would fail there with the rows already written.
        if let Some(hash) = publication_mapping
            .as_ref()
            .and_then(|mapping| mapping.git_hash.as_deref())
        {
            let recorded = self
                .storage
                .snapshot_versions(&artifact)
                .await
                .map_err(IngestError::ReadMappings)?;
            if let Some(existing) = recorded
                .iter()
                .find(|row| row.git_hash.as_deref() == Some(hash) && row.snapshot != version)
            {
                return Err(IngestError::CommitAlreadyIngested {
                    git_hash: hash.to_owned(),
                    existing_snapshot: existing.snapshot.value(),
                });
            }
        }

        // A branch line moves forward along first parents only, so the
        // checked-out branch's tip must follow the newest commit it ingested.
        if git_root {
            let recorded = self
                .storage
                .snapshot_versions(&artifact)
                .await
                .map_err(IngestError::ReadMappings)?;
            let ancestry =
                crate::release::ancestry(repo, &artifact.branch, &recorded).map_err(|source| {
                    IngestError::Git {
                        repo: repo.to_owned(),
                        source,
                    }
                })?;
            match ancestry {
                crate::release::Ancestry::Follows => {}
                crate::release::Ancestry::Side { tip, newest } => {
                    return Err(IngestError::SideCommit {
                        commit: tip,
                        newest,
                        repo: repo.to_owned(),
                        artifact: artifact.clone(),
                    });
                }
                crate::release::Ancestry::Rewritten { tip, lost } => {
                    return Err(IngestError::HistoryRewritten {
                        tip,
                        lost,
                        repo: repo.to_owned(),
                        artifact: artifact.clone(),
                    });
                }
                // Stopgap until an older commit slides in between ingested
                // ones: card
                // three-axes-the-tickets-git-by-time-decimal-semver-slide-in-2026-11-30,
                // removed by the last of its tickets 19, 20 and 22 to land.
                crate::release::Ancestry::Older { tip, newest } => {
                    return Err(IngestError::OlderCommit {
                        commit: tip,
                        newest,
                        branch: artifact.branch.to_string(),
                    });
                }
            }
        }

        // An open edit session OUTRANKS this ingest. Placed above every write —
        // and above the walk and the language-server spawn, which cost real work
        // an ingest that cannot proceed should never buy. A working band is what
        // an agent mid-edit looks like, so sweeping it to make room for candidate
        // work destroys the edit with nothing published in its place.
        //
        // A read failure REFUSES too: treating an unreadable band as "no session"
        // would restore the destructive path through the back door.
        if let Some(state) = self
            .storage
            .working_band_state(&artifact)
            .await
            .map_err(IngestError::ReadWorkingBand)?
        {
            return Err(IngestError::EditSessionOpen(EditSessionOpen {
                artifact: artifact.clone(),
                band: state.band,
                row_count: state.row_count,
            }));
        }
        #[cfg(test)]
        self.run_test_injection(TestInjectAt::AfterWorkingBandCheck)
            .await;

        // A configured runtime is meaningful only against an actual vector
        // capability at the same fixed width. Reject this pure configuration
        // mismatch before any walk or build work.
        if let Some(runtime) = self.content_embedding.as_ref() {
            let vector = self
                .storage
                .vector()
                .ok_or(IngestError::EmbeddingCapabilityUnavailable)?;
            if vector.dim() != runtime.dimension() {
                return Err(IngestError::EmbeddingDimensionMismatch {
                    runtime: runtime.dimension(),
                    storage: vector.dim(),
                });
            }
        }

        // Every refusal about what the walk found leaves the store untouched.
        let phase = PhaseClock::start(timings, &artifact, "walk");
        let walk = walker::walk_source_declared(&source, &self.skip_list, &self.call_ignore)
            .map_err(|source| IngestError::Walk {
                repo: repo.to_owned(),
                source,
            })?;
        *left_out = LeftOut {
            ignored_by_call: walk.ignored_by_call,
            not_read: walk.not_read.clone(),
            plain_text: None,
        };
        let walked = walk.files;
        // Parse-or-refuse, FIRST among the walk's refusals: no
        // declaration can make these files parse, so a user fixing a type or a
        // prompt set first would only meet this after. A paged document with no
        // reader is unparseable here, never skipped.
        let need_reader: Vec<Utf8PathBuf> = if self.doc_loader.is_some() {
            Vec::new()
        } else {
            walked
                .iter()
                .filter(|file| file.route == Route::Doc)
                .map(|file| file.path.clone())
                .collect()
        };
        let unparseable = Unparseable::from_files(&walk.unsupported, &need_reader)
            .map(|refusal| refusal.with_not_read(walk.not_read.clone()));
        // Parsable, but in a language the settings do not declare: no unit
        // rule or server stands behind its graph, and the plain-text route never
        // reaches it.
        let unsupported = UnsupportedLanguage::from_files(
            walked.iter().filter_map(|file| match file.route {
                Route::Bage(lang) => Some((lang.name(), &file.path)),
                Route::Doc | Route::PlainText | Route::Jsonl | Route::EnvTemplate => None,
            }),
            &self.language_servers,
        );
        // Every file no server could load is named in the same refusal, so a
        // user fixing these never meets those on the next run. Only looked
        // for here when something already refuses: otherwise the check below,
        // after the parse, names them alone.
        let unserved = if unparseable.is_some() || unsupported.is_some() {
            match lsp_detect::detect(
                walked.iter().filter_map(|file| match file.route {
                    Route::Bage(lang) => Some(lang.name()),
                    Route::Doc | Route::PlainText | Route::Jsonl | Route::EnvTemplate => None,
                }),
                &self.language_servers,
            ) {
                Ok(detected) => lsp_detect::unserved_layout(
                    walked.iter().filter_map(|file| match file.route {
                        Route::Bage(lang) => Some((lang.name(), file.path.as_path())),
                        Route::Doc | Route::PlainText | Route::Jsonl | Route::EnvTemplate => None,
                    }),
                    &detected,
                    &self.language_servers,
                    source.is_committed_tree(),
                    |path| source.has_file(path),
                ),
                // A missing server is its own refusal, raised below once the
                // files themselves pass.
                Err(_) => Vec::new(),
            }
        } else {
            Vec::new()
        };
        if let Some(refused) = crate::unparseable::Refused::of(unparseable, unsupported, unserved) {
            return Err(refused_error(refused));
        }
        // The text routes are chosen by name, not by reading, so their bytes
        // are read here, after every refusal that needs no file content: a
        // key, a file that is not text or one over the plain-text size limit
        // is left out, and a file that is not what its route says refuses the
        // ingest before anything is written. A plain-text file's screened
        // bytes are handed to the build, so the build reads only a file past
        // the held budget again, and checks it again.
        let split_size = self.split_size();
        let plain_text_max_bytes = self.skip_list.plain_text_max_bytes.bytes;
        let screen = {
            let source = Arc::clone(&source);
            tokio::task::spawn_blocking(move || {
                screen_text_routes(
                    walked,
                    |path| source.size(path),
                    |path, limit| source.read_head(path, limit),
                    |path| source.read(path),
                    split_size,
                    TextLimits {
                        max_bytes: plain_text_max_bytes,
                        held_budget: HELD_TEXT_BUDGET,
                    },
                )
            })
            .await
            .expect("ingest text screen panicked")
            .map_err(|(path, source)| IngestError::Build(RunFileError::Read { path, source }))?
        };
        for (reason, path) in screen.left_out {
            left_out.not_read.push(reason, path);
        }
        let walked = screen.kept;
        let mut held = screen.held;
        let plain_text_files: Vec<Utf8PathBuf> = walked
            .iter()
            .filter(|file| file.route == Route::PlainText)
            .map(|file| file.path.clone())
            .collect();
        if !screen.failures.is_empty() {
            return Err(crate::unparseable::TextRouteRefusal {
                failures: screen.failures,
                not_read: left_out.not_read.clone(),
            }
            .into());
        }
        if !plain_text_files.is_empty() {
            let report = crate::report::PlainTextReport::new(plain_text_files, split_size.chars());
            tracing::warn!(
                artifact = %artifact,
                files = report.files.len(),
                size_chars = report.size_chars,
                splitter_version = report.splitter_version,
                "{}",
                report.warning
            );
            left_out.plain_text = Some(report);
        }
        // Read-only, and ahead of the type check because their files are kinds
        // the declared type must cover too.
        let surfaces = self.walk_surfaces(repo, &source, &artifact, version)?;
        if let Some(cover) = &self.artifact_type {
            // The plain-text route is the call's own default for files with
            // no parser, so it is honoured under any type; every other kind
            // must be one the type covers.
            cover.check(
                walked
                    .iter()
                    .filter(|file| file.route != Route::PlainText)
                    .map(|file| (&file.path, file.route.kind_name(&file.path)))
                    .chain(surfaces.kinds.iter().map(|(p, k)| (p, (*k).to_owned()))),
            )?;
        }
        phase.finish(walked.len());

        // The server plan reads only the walk, so the servers start here and
        // load beside the reads, the parse and the documents below. Its own
        // refusals are reported after the parse and the gate, so a parse or
        // gate error is reported ahead of them, and a refused plan starts
        // nothing.
        let start_trace = request_trace.map(|_| Arc::new(DeferredTrace::default()));
        let detected = match self.server_plan(repo, &artifact, &walked, &source) {
            Ok(ServerPlan {
                detected,
                projects,
                session: Some(session),
            }) => {
                timings.log_files("lsp.start");
                *start = Some(ServerStart::spawn(
                    &artifact,
                    ServerStartPlan {
                        pool: Arc::clone(&self.session_pool),
                        session,
                        source: Arc::clone(&source),
                        detected: detected.clone(),
                        projects,
                        trace: start_trace
                            .clone()
                            .map(|deferred| deferred as Arc<dyn RequestTraceSink>),
                        #[cfg(test)]
                        ended: self.server_start_ended.clone(),
                    },
                ));
                Ok(detected)
            }
            other => other.map(|plan| plan.detected),
        };
        #[cfg(test)]
        self.run_test_injection(TestInjectAt::BesideServerStart)
            .await;

        // Ingest never sweeps working rows: the check above has no
        // lock, so an edit can still land before the candidate applies, and a
        // sweep here would destroy it. The candidate-apply transaction re-checks
        // under its write lock and refuses instead. Nothing is reconciled, so the
        // report's reconcile section is always empty.
        let reconcile = hylla_storage::ReconcileReport::empty();

        // Pinned BEFORE graph planning or provider work. The candidate
        // transaction compares this exact epoch under its write lock, closing
        // same-snapshot/in-place races that head or high-water checks cannot
        // observe. Matching checkpoint replay still reads the current value here,
        // but storage deliberately ignores the retry-local epoch in favor of the
        // first retained winner.
        let expected_mutation_epoch = self
            .storage
            .artifact_mutation_epoch(&artifact)
            .await
            .map_err(IngestError::ReadCheckpoint)?;

        let mut prior_nodes = HashMap::new();
        let mut prior_edges = Vec::new();
        let checkpoint_started_without_base =
            same_candidate_checkpoint.is_some_and(|checkpoint| checkpoint.base_snapshot.is_none());
        if !checkpoint_started_without_base {
            let phase = PhaseClock::start(timings, &artifact, "read.prior");
            prior_nodes = read_base_nodes(
                self.storage.as_ref(),
                &Scope::Artifact(artifact.clone()),
                request_base,
            )
            .await
            .map_err(IngestError::ReadCheckpointBase)?;
            // Only a graph with nodes has edges to compare against.
            if !prior_nodes.is_empty() {
                let mut rows = self.storage.edges(EdgeQuery {
                    scope: Some(Scope::Artifact(artifact.clone())),
                    snapshot: request_base.map(SnapshotPredicate::at),
                    ..Default::default()
                });
                while let Some(edge) = rows.next().await {
                    prior_edges.push(edge.map_err(IngestError::ReadCheckpointBase)?);
                }
            }
            phase.finish(prior_nodes.len() + prior_edges.len());
        }
        // Before any build or provider work, and before the first node write.
        if self.structural_only {
            let nodes = prior_nodes.values().filter(|n| carries_vectors(n)).count();
            if nodes > 0 {
                return Err(IngestError::StructuralOnlyOverEmbedded { nodes });
            }
        }

        // One slot per walked file, keyed by walk index so results reassemble
        // in walk order regardless of task completion order — this is what
        // makes the parallel `ChangeSet`/report byte-identical to a serial run.
        let mut per_file: Vec<Option<FileWork>> = (0..walked.len()).map(|_| None).collect();

        // Per-file cross-file FACTS (bage import/export + scope/occurrence),
        // keyed by walk index like `per_file`. Filled only for
        // `Route::Bage` code files (markdown/unsupported languages yield `None`);
        // consumed by the single-writer imports + references passes below
        // AFTER every worker finishes.
        let mut per_file_facts: Vec<Option<FileFacts>> = (0..walked.len()).map(|_| None).collect();

        // Each file's minted kinds, keyed by walk index: what the plan gate
        // reads, taken from the one parse rather than a parse of its own.
        let mut minted: Vec<Option<MintedKinds>> = (0..walked.len()).map(|_| None).collect();
        // Every declaration's name start, where the server passes ask about it.
        let mut name_starts: HashMap<NodeId, u64> = HashMap::new();

        let phase = PhaseClock::start(timings, &artifact, "parse");
        // `Route::Bage` (code/markdown) fans out: `workers` tasks pull from a
        // shared index-tagged queue, each parsing on the blocking pool — so at
        // most `workers` parses run at once — then building. Workers PRODUCE
        // nodes/edges only and never write; the single `apply` below is the
        // sole writer.
        let bage: Vec<(usize, WalkedFile)> = walked
            .iter()
            .enumerate()
            .filter(|(_, f)| matches!(f.route, Route::Bage(_)))
            .map(|(idx, f)| (idx, f.clone()))
            .collect();

        if !bage.is_empty() {
            let workers = concurrency.max(1).min(bage.len());
            let queue = Arc::new(std::sync::Mutex::new(bage.into_iter()));
            let units = Arc::new(self.embedding_units.clone());
            let split = self.split_size();
            let mut set: JoinSet<Vec<BageWorkerItem>> = JoinSet::new();
            for _ in 0..workers {
                let queue = Arc::clone(&queue);
                let parser = Arc::clone(&self.parser);
                let units = Arc::clone(&units);
                let artifact = artifact.clone();
                let cancel = cancel.clone();
                let source = Arc::clone(&source);
                set.spawn(async move {
                    let mut out = Vec::new();
                    loop {
                        if cancel.is_cancelled() {
                            break;
                        }
                        // Lock held only to pop the next unit — never across
                        // the `.await` below (std `Mutex`, no async guard).
                        let next = queue.lock().expect("ingest work queue poisoned").next();
                        let Some((idx, file)) = next else { break };
                        let parsed = {
                            let (parser, source, units, file) = (
                                Arc::clone(&parser),
                                Arc::clone(&source),
                                Arc::clone(&units),
                                file.clone(),
                            );
                            tokio::task::spawn_blocking(move || {
                                runner::parse_bage_file(&parser, &source, &file, |language| {
                                    units.re_export_rule(language)
                                })
                            })
                            .await
                            .expect("ingest parse worker panicked")
                        };
                        let res = match parsed {
                            Ok(parsed) => build_bage_file(
                                &artifact, version, &file, &parsed, split,
                            )
                            .map(|built| {
                                let kinds = parsed.minted_kinds();
                                (built, kinds, parsed.into_facts())
                            }),
                            Err(e) => Err(e),
                        };
                        out.push((idx, file.path, res));
                    }
                    out
                });
            }

            while let Some(joined) = set.join_next().await {
                // A worker panic is a real bug (parse/build invariant break),
                // not an ingest input error — surface it loudly rather than
                // masking it as a skipped file. Dropping `set` on this return
                // aborts any still-running siblings.
                let batch = joined.expect("ingest build worker panicked");
                for (idx, path, res) in batch {
                    let (mut out, kinds, facts) = res.map_err(IngestError::from_bage)?;
                    if out.outside_not_text {
                        left_out
                            .not_read
                            .push(crate::not_read::NotReadReason::NotText, path.clone());
                    }
                    name_starts.extend(std::mem::take(&mut out.name_starts));
                    minted[idx] = Some(kinds);
                    per_file[idx] = Some(FileWork::Built { path, out });
                    per_file_facts[idx] = facts;
                }
            }
        }
        #[cfg(test)]
        self.run_test_injection(TestInjectAt::ParseEnded).await;
        if cancel.is_cancelled() {
            return Err(IngestError::CancelledAfterReconcile { reconcile });
        }
        phase.finish(walked.len());

        // On what the parse found, and before the first write: the page
        // builder below stores blobs.
        if let Some(gate) = &self.plan_gate {
            let phase = PhaseClock::start(timings, &artifact, "gate");
            let read = |path: &Utf8Path| source.read(path);
            let plan = plan_of(
                walked.iter().zip(minted).map(|(file, kinds)| match kinds {
                    Some(kinds) => Ok((file, kinds)),
                    None => runner::minted_kinds(&self.parser, &read, file).map(|k| (file, k)),
                }),
                &self.embedding_units,
                &self.language_containers,
            )
            .map_err(IngestError::from_bage)?;
            gate.check(&plan).map_err(IngestError::PlanRefused)?;
            phase.finish(walked.len());
        }

        // The plan's refusal, held since the walk, is reported here: after the
        // parse and the gate, before the first write.
        let detected = detected?;

        let phase = PhaseClock::start(timings, &artifact, "documents");
        // Pages and plain text chunk at the same declared size, from the same
        // cap-checked source, as the content split below; pages under the
        // type's splitter, plain text under its own route's rule.
        let page_split = self.split_size();
        let splitter = self.splitter();
        // `Route::Doc` stays serial: its `DocLoader` is not `Send`, so it
        // cannot cross a `JoinSet` task boundary. These are the minority
        // (papers/PDFs) and pdfium is a process-global `OnceCell` anyway. The
        // text routes are a read and a split, too cheap to fan out.
        for (idx, file) in walked
            .iter()
            .enumerate()
            .filter(|(_, f)| !matches!(f.route, Route::Bage(_)))
        {
            if cancel.is_cancelled() {
                return Err(IngestError::CancelledAfterReconcile { reconcile });
            }
            // Taken, so each file's held bytes are dropped once it is built.
            let src = build_bytes(
                file,
                held.get_mut(idx).and_then(Option::take),
                |path| source.size(path),
                |path| source.read(path),
                plain_text_max_bytes,
            )
            .map_err(|source| {
                IngestError::Build(RunFileError::Read {
                    path: file.path.clone(),
                    source,
                })
            })?;
            let outcome = runner::run_file(
                &self.parser,
                self.doc_loader.as_deref(),
                self.blobs.as_ref(),
                &artifact,
                version,
                &source,
                file,
                src,
                page_split,
                splitter,
            )
            .await?;
            per_file[idx] = Some(FileWork::from_outcome(&file.path, outcome));
        }

        // Cooperative cancellation may have left some slots unbuilt; do not
        // apply a partial batch.
        if cancel.is_cancelled() {
            return Err(IngestError::CancelledAfterReconcile { reconcile });
        }
        phase.finish(walked.len());

        if request_trace.is_some() {
            *trace = crate::lsp::trace::RunTrace::open(request_trace)?;
        }

        if let Some(start_trace) = &start_trace {
            start_trace.attach(trace).await;
        }

        // The servers began their start at the walk; it ends here at the
        // latest, and they load their projects while the graph is assembled
        // below.
        if let Some(server_start) = start.take() {
            *lease = Some(server_start.join(timings, &artifact).await?);
            if let Some(session) = lease.as_ref() {
                tracing::info!(
                    artifact = %artifact,
                    server_pids = ?session.server_pids(),
                    reused = session.reused(),
                    "ingest language-server lease"
                );
            }
        }

        let phase = PhaseClock::start(timings, &artifact, "assemble");
        // Fold per-file results in walk order — identical accumulation order
        // to the original serial for-loop.
        let scope = Scope::Artifact(artifact.clone());
        let mut nodes: Vec<Node> = Vec::new();
        let mut edges: Vec<Edge> = Vec::new();
        let mut evict_file_paths: Vec<Utf8PathBuf> = Vec::new();
        let mut files_ingested = 0u64;
        let mut blobs_stored = 0u64;
        let mut doc_links = Vec::new();
        for slot in per_file {
            let FileWork::Built { path, out } =
                slot.expect("every walked file was processed on a non-cancelled run");
            nodes.extend(out.nodes);
            edges.extend(out.edges);
            blobs_stored += out.blobs_stored;
            doc_links.extend(out.doc_links);
            evict_file_paths.push(path);
            files_ingested += 1;
        }

        // Every walked file is built now, so each Markdown link finds its
        // target among them; before the split, which re-points an edge whose
        // end it divides.
        let (link_edges, doc_links) =
            crate::doc_links::resolve(&artifact, version, &evict_file_paths, &nodes, &doc_links);
        edges.extend(link_edges);

        // Cross-file edges come from a language server and from nowhere else.
        // A walked code language with no server therefore gets
        // its nodes and NO cross-file edge — and the gap is NAMED here rather
        // than left for a reader to mistake for "this file depends on nothing".
        // INFO, not WARN: the report field is the surface a caller acts on, and
        // an undeclared server is an ordinary declaration state, not a failure.
        let unserved_languages = unserved_languages(&walked, &detected, &self.language_servers);
        if !unserved_languages.is_empty() {
            tracing::info!(
                artifact = %artifact,
                unserved = ?unserved_languages,
                "no language server for these languages: their files carry no cross-file edges"
            );
        }

        // A server with no declared ready signal is gated by a probe alone, and
        // a probe passes on a server that is still loading. Its empty answers
        // then read as code that calls nothing, so the server is NAMED: the
        // graph alone cannot show which edges rest on that weaker gate.
        let servers_without_ready_signal = servers_without_ready_signal(&detected);
        if !servers_without_ready_signal.is_empty() {
            tracing::warn!(
                artifact = %artifact,
                servers = ?servers_without_ready_signal,
                "language servers queried with no declared ready signal: edges may be missing \
                 if one answered while loading"
            );
        }

        // Build-surface walkers: the main structural walk deliberately
        // routes lockfiles and workflows AWAY from itself via
        // `crate::surfaces::classify` (EXCLUSIVE routing) — so these two
        // narrow walkers are the ONE place a real ingest mints them, with no
        // colliding bage node at the same id. They run HERE in the read
        // phase (sync, no storage writes of their own) and fold straight into
        // the SAME `nodes`/`edges` so ONE atomic `apply` lands the build-surface
        // nodes + the within-corpus `deps.Package`/`depends_on` graph alongside
        // everything else — no partial visibility, and re-ingest churns the
        // open windows forward-only just like a code node (no DuplicateNodeId,
        // ids are stable per (artifact, path)). Per-surface unresolved counts
        // fold into the report below (NO SILENT CAPS).
        let WalkedSurfaces {
            lockfile,
            workflows,
            kinds: _,
        } = surfaces;
        nodes.extend(lockfile.output.nodes);
        edges.extend(lockfile.output.edges);
        let lockfile_dependencies = lockfile.dependency_reports;
        nodes.extend(workflows.nodes);
        edges.extend(workflows.edges);

        // Last, so the containers see every file node: a package groups the
        // files the language binds together, and the artifact node closes the
        // containment tree above them.
        let (containers, undeclared) =
            build_containers(&artifact, version, &nodes, &self.language_containers);
        if !undeclared.is_empty() {
            tracing::info!(
                artifact = %artifact,
                languages = ?undeclared,
                "no container above the file is declared; files hang from the artifact"
            );
        }
        nodes.extend(containers.nodes);
        edges.extend(containers.edges);

        // Content is stored ONCE, and this runs BEFORE the split: a container
        // that reached the split still carrying its bytes would hand them to
        // pieces, and a piece that gained no child would then keep bytes a
        // child of another piece already holds. Stripped first,
        // such a unit splits as a locator-only one instead.
        crate::builder::code::strip_container_content(&mut nodes, &edges);

        // Split size IS node parsing size, so this is the last point an edge
        // can be re-pointed: past the ChangeSet an edge would name an id the
        // split removed.
        //
        // The same size with or without embeddings, so a structure-only graph
        // holds the nodes an enriched one would.
        let size = self.split_size();
        let content_splits = {
            // What splits is what the embedding plan below would embed. A kind
            // the declaration cannot speak for is left whole, and the plan
            // refuses it loudly by name.
            let units = &self.embedding_units;
            let is_content_unit = |node: &Node| -> bool { units.embeds_content(&node.core) };
            // A locator-only unit embeds its region, read from the same tree
            // the embedding plan reads; one read per file.
            let files: std::cell::RefCell<HashMap<Utf8PathBuf, Option<Vec<u8>>>> =
                std::cell::RefCell::default();
            let region_text = |node: &Node| -> Option<String> {
                let locator = node.core.locator.as_ref()?;
                let mut files = files.borrow_mut();
                let bytes = files
                    .entry(locator.file_path.clone())
                    .or_insert_with(|| source.read(&locator.file_path).ok())
                    .as_ref()?;
                let start = usize::try_from(locator.start_byte).ok()?;
                let end = usize::try_from(locator.end_byte).ok()?;
                let region = bytes.get(start..end)?;
                std::str::from_utf8(region).ok().map(str::to_owned)
            };
            let split = crate::split::split_oversized_units(
                &mut nodes,
                &mut edges,
                size,
                splitter,
                &is_content_unit,
                &region_text,
            )?;
            for unit in &split.units {
                tracing::info!(
                    node = %unit.original,
                    chars = unit.chars,
                    limit = size.chars(),
                    pieces = unit.pieces.len(),
                    "content over the declared split size; split into enumerated pieces"
                );
            }
            let moved = piece_names(&name_starts, &split.units, &nodes);
            name_starts.extend(moved);
            // The user declared a size and the system acted on it, so the
            // report says so: a unit that silently became eleven nodes is the
            // class NO SILENT CAPS exists for.
            ContentSplitReport {
                limit_chars: Some(size.chars()),
                units: split.units,
            }
        };

        // A file the base holds open that this ingest produced nothing for —
        // deleted, or left out by the declaration since — is evicted too, so
        // the graph stops serving it. Only a branch is known to be the whole
        // artifact: a directory may be one of several subtrees sharing it, and
        // a directory ingest therefore names only what it walked.
        if source.is_committed_tree() {
            evict_file_paths.extend(vanished_paths(
                &artifact,
                &prior_nodes,
                &nodes,
                &evict_file_paths,
            ));
            let unread_ecosystems: BTreeSet<&str> = lockfile_dependencies
                .iter()
                .filter(|lock| lock.not_read.as_ref().is_some_and(|why| !why.shadowed))
                .map(|lock| lock.ecosystem.as_str())
                .collect();
            evict_file_paths.extend(vanished_packages(
                &artifact,
                &prior_nodes,
                &nodes,
                &unread_ecosystems,
            ));
        }
        let mut cs = ChangeSet {
            scope,
            evict_file_paths,
            nodes,
            edges,
        };
        phase.finish(cs.nodes.len());

        let phase = PhaseClock::start(timings, &artifact, "rules");
        // Built from the nodes this ingest actually produced, so the report
        // names the rule that governed THIS walk rather than the whole
        // declaration; a language the declaration misses is fatal, not an
        // omitted row a reader would mistake for "no code of that language".
        // Resolved before planning so the refusal costs no provider call.
        let embedding_rules = if self.embedding_units.is_empty() {
            EmbeddingRuleProvenance::Undeclared
        } else {
            let languages: BTreeSet<&str> = cs
                .nodes
                .iter()
                .filter_map(|n| crate::router::node_language(&n.core))
                .collect();
            EmbeddingRuleProvenance::Declared {
                languages: self.embedding_units.rule_provenance(languages)?,
            }
        };

        // Eligible content without a declaration is invalid input, and the
        // built nodes are the earliest point eligibility is knowable. Rejecting
        // here also precedes the same-candidate checkpoint replay: a vectorless
        // candidate carrying eligible content must not replay either.
        //
        // A DECLARED structural-only ingest is the one exception:
        // its nodes publish vector-less and every one says so. Labelled
        // here, after the last node is built and before the request digest, so
        // a checkpoint authenticates the labels it publishes.
        if self.structural_only {
            for node in &mut cs.nodes {
                node.core.structural_only = true;
            }
        } else if self.content_embedding.is_none() {
            let eligible_nodes = eligible_content_count(&cs.nodes);
            if eligible_nodes > 0 {
                return Err(IngestError::MissingEmbeddingDeclaration { eligible_nodes });
            }
        }
        phase.finish(cs.nodes.len());

        // Provider-independent preparation completes before the request digest.
        // A matching durable checkpoint can therefore be authenticated without
        // contacting a nondeterministic or costly provider again.
        let phase = PhaseClock::start(timings, &artifact, "embedding.plan");
        let prepare = |scope: &Scope, nodes: &[Node]| match self.content_embedding.as_ref() {
            None => Ok(None),
            Some(runtime) => {
                let plan = plan_content_embeddings(
                    EmbeddingCapability::Configured {
                        dim: runtime.dimension(),
                    },
                    scope,
                    &self.embedding_units,
                    nodes,
                )
                .map_err(|source| IngestError::EmbeddingAfterReconcile {
                    reconcile: Box::new(reconcile.clone()),
                    source: EmbeddingExecutionError::Plan(Box::new(source)),
                })?;
                let EmbeddingPlan::Ready(plan) = plan else {
                    unreachable!("configured capability always produces a ready plan")
                };
                resolve_embedding_inputs(plan, |path| source.read(path))
                    .map(Some)
                    .map_err(|source| IngestError::EmbeddingAfterReconcile {
                        reconcile: Box::new(reconcile.clone()),
                        source: EmbeddingExecutionError::Resolve(Box::new(source)),
                    })
            }
        };
        let mut prepared = prepare(&cs.scope, &cs.nodes)?;

        // Deterministic and provider-free, so it runs before checkpoint replay
        // and before any request: an over-cap refusal costs no tokens.
        if let (Some(runtime), Some(prepared)) =
            (self.content_embedding.as_ref(), prepared.as_ref())
        {
            refuse_over_cap_preflight(
                runtime,
                prepared,
                &embedding_logical_run_id(&artifact, version),
            )
            .map_err(|source| IngestError::EmbeddingAfterReconcile {
                reconcile: Box::new(reconcile.clone()),
                source: EmbeddingExecutionError::Preflight(Box::new(source)),
            })?;
        }
        phase.finish(prepared.as_ref().map_or(0, |p| p.inputs().len()));

        // After every local refusal, so a server query is never spent on a
        // candidate that would be refused anyway; before the request digest,
        // so the edges are part of what a checkpoint authenticates.
        let mut implements_gaps = Vec::new();
        let mut declared_body_gaps = Vec::new();
        let mut call_hierarchy_gaps = Vec::new();
        let mut call_gap_kinds = BTreeMap::new();
        let mut unnamed_units = Vec::new();
        let mut unnamed_implementations = Vec::new();
        let mut re_export_gaps = Vec::new();
        let mut unresolved_imports = Vec::new();
        if let Some(lease) = lease.as_mut() {
            let phase = PhaseClock::start(timings, &artifact, "depth");
            // Read once, before the passes add edges of their own: only
            // `contains` feeds it, and no pass emits one.
            let depth = ContainmentDepth::of(&cs.edges);
            phase.finish(cs.edges.len());
            let phase = PhaseClock::start(timings, &artifact, "gates.plan");
            let root = lease.checkout_root().to_owned();
            let parallelism = lease.policy().query_parallelism;
            let in_flight = lease.policy().query_in_flight;
            let facts: Vec<FileFacts> = per_file_facts.into_iter().flatten().collect();
            // Every pass reads its files from here, each read and indexed once.
            let documents = Documents::new(Arc::clone(&source));
            let scopes: Vec<crate::lsp::session::SessionScope> =
                lease.sessions().scopes().cloned().collect();
            let ready = Arc::new(
                ReadyGates::plan(
                    &scopes,
                    &facts,
                    &cs.nodes,
                    &name_starts,
                    &documents,
                    &self.embedding_units,
                )
                .map_err(CallEdgeError::from)?,
            );
            phase.finish(scopes.len());
            // Each session asks every pass in turn as soon as its server is
            // ready, so the passes run side by side: their own phases overlap,
            // and `lsp.passes` is their wall time. Its head, until the last
            // server was ready, is the warm-up.
            trace.check()?;
            lease.sessions().set_trace(trace.sink("lsp.calls"));
            let phase = PhaseClock::start(timings, &artifact, "lsp.passes");
            let plans = match lsp_passes::plan(
                lease.sessions(),
                &self.embedding_units,
                &documents,
                &name_starts,
                &facts,
                &artifact,
                &cs.nodes,
                &cs.edges,
                &depth,
            ) {
                Ok(plans) => Arc::new(plans),
                Err(error) => {
                    // Planning asks no server, so no warm-up is recorded, and
                    // dropping `phase` ends `lsp.passes` as incomplete.
                    drop(phase);
                    return Err(error.into());
                }
            };
            let asked = lsp_passes::ask(
                lease.sessions(),
                &plans,
                &root,
                parallelism,
                in_flight,
                &ready,
                trace,
            )
            .await;
            let (warm_up, spans) = (asked.warm_up, asked.spans.clone());
            let folded = lsp_passes::fold(
                &plans,
                asked,
                &root,
                lease.sessions().call_timeout(),
                &documents,
                &artifact,
                version,
            );
            record_passes(
                phase,
                warm_up,
                &spans,
                folded.as_ref().ok().map(lsp_passes::Folded::counts),
            );
            let folded = folded?;
            trace.check()?;
            let lsp_passes::Folded {
                mut calls,
                mut imports,
                implements,
                re_exports,
                bodies,
            } = folded;
            if !calls.unnamed_units.is_empty() {
                tracing::info!(
                    artifact = %artifact,
                    unnamed_units = ?calls.unnamed_units,
                    "call hierarchy: units with no name inside their span, and no binding name \
                     their server places a call item at, were not queried"
                );
            }
            calls.retain_known(
                &prior_nodes,
                &prior_edges,
                &cs.nodes,
                &cs.edges,
                &re_exports.edges,
                version,
            );
            unnamed_units = calls.unnamed_units;
            // Warn, not info: each is a unit with no `calls` edge that may well
            // call something.
            if !calls.unplaced.is_empty() {
                tracing::warn!(
                    artifact = %artifact,
                    unplaced = ?calls.unplaced,
                    "call hierarchy: declarations the ready server placed no callable at carry \
                     no calls edge"
                );
            }
            if !calls.missed.is_empty() || !calls.unplaced.is_empty() {
                for node in &cs.nodes {
                    let id = &node.core.id;
                    let reason = calls.missed.get(id);
                    if reason.is_some() || calls.unplaced.binary_search(id).is_ok() {
                        call_gap_kinds.insert(id.to_string(), node.core.kind.to_string());
                        call_hierarchy_gaps.push(crate::report::CallHierarchyGap {
                            node_id: id.to_string(),
                            path: crate::ask_again::file_of(node).map(ToString::to_string),
                            reason: reason.map(|text| (*text).to_owned()),
                        });
                    }
                }
                call_hierarchy_gaps.sort_unstable();
            }
            let mut external = calls.external;
            for node in &mut cs.nodes {
                if let Some(called) = external.remove(&node.core.id) {
                    node.core.external_calls = called;
                }
            }
            debug_assert!(
                external.is_empty(),
                "every queried unit is a node of the candidate"
            );
            cs.edges.extend(calls.edges);

            if !imports.external.is_empty() {
                tracing::info!(
                    artifact = %artifact,
                    external = ?imports.external,
                    "go-to-definition: imported names defined outside the ingested tree carry no edge"
                );
            }
            let mut gaps: BTreeMap<_, Vec<_>> = BTreeMap::new();
            for import in &imports.unresolved {
                let reason = import
                    .reason
                    .as_deref()
                    .unwrap_or("The language server could not resolve this import.");
                gaps.entry((&import.path, reason))
                    .or_default()
                    .push(&import.name);
            }
            for ((path, reason), names) in gaps {
                tracing::warn!(artifact = %artifact, file = %path, ?names, %reason, "import targets incomplete");
            }
            imports.retain_known(&prior_nodes, &prior_edges, &cs.nodes, &cs.edges, version);
            unresolved_imports = imports.unresolved;
            cs.edges.extend(imports.edges);

            if !implements.unsupported_languages.is_empty() {
                tracing::info!(
                    artifact = %artifact,
                    languages = ?implements.unsupported_languages,
                    "implementation: servers advertising no `implementationProvider` were not \
                     asked, so no `implements` edge of theirs is an absence of evidence"
                );
            }
            if !implements.unqueried_languages.is_empty() {
                tracing::info!(
                    artifact = %artifact,
                    languages = ?implements.unqueried_languages,
                    "implementation: served languages whose declared rules class no declaration \
                     implementable were asked nothing, so zero `implements` edges of theirs is \
                     evidence about the declaration, never about the code"
                );
            }
            if !implements.unnamed_declarations.is_empty() {
                tracing::info!(
                    artifact = %artifact,
                    unnamed_declarations = ?implements.unnamed_declarations,
                    "implementation: declarations whose name is absent from their span were not \
                     queried"
                );
            }
            implements_gaps = implements.gaps();
            unnamed_implementations = implements.unnamed_declarations;
            cs.edges.extend(implements.edges);

            if !re_exports.external.is_empty() {
                tracing::info!(
                    artifact = %artifact,
                    external = ?re_exports.external,
                    "re-exports: names defined outside the ingested tree carry no edge"
                );
            }
            // Warn, not info: each gap is a node summarised without what it
            // exposes.
            if !re_exports.gaps.is_empty() {
                tracing::warn!(
                    artifact = %artifact,
                    gaps = ?re_exports.gaps,
                    "re-exports: statements left with no edge to what they expose"
                );
            }
            re_export_gaps = re_exports.gaps;
            cs.edges.extend(re_exports.edges);

            declared_body_gaps = bodies.gaps();
            // Warn, not info: each gap is a summary grounded in nothing, and every container
            // above it waits on that summary.
            if !bodies.unresolved.is_empty() {
                tracing::warn!(
                    artifact = %artifact,
                    unresolved = ?bodies.unresolved,
                    "declared bodies: body-less containers the server placed nowhere in the \
                     tree; each is offered with nothing below it"
                );
            }
            if !bodies.unnamed.is_empty() {
                tracing::warn!(
                    artifact = %artifact,
                    unnamed = ?bodies.unnamed,
                    "declared bodies: body-less containers whose name is absent from their span \
                     were not queried; each is offered with nothing below it"
                );
            }
            cs.edges.extend(bodies.edges);
        }
        // Before the carry-over keeps unchanged rows out of `cs.nodes`, so each
        // gap's declaration is still there to place. An absent server, or one
        // that may still be loading, cannot establish which files are complete.
        let unnamed_calls = Some(call_coverage::unnamed(
            &cs.nodes,
            &unnamed_units,
            &content_splits,
        ));
        let gap_files = if can_record_gap_files(
            lease.is_some(),
            servers_without_ready_signal.is_empty(),
            unserved_languages.is_empty(),
            source.is_committed_tree(),
            implements_gaps.iter().all(|gap| {
                gap.reason == crate::report::ImplementsGapReason::NothingDeclaredImplementable
            }),
        ) {
            checkpoint_receipt::gap_files(
                &cs.nodes,
                &unresolved_imports,
                &re_export_gaps,
                &call_hierarchy_gaps,
                &declared_body_gaps,
                &unnamed_units,
                &unnamed_implementations,
            )
        } else {
            None
        };

        if let Some(mut finished) = lease.take() {
            finished.sessions().set_trace(trace.sink("lsp.close"));
            warn_close_failures(finished.release().await);
        }
        trace.finish().await?;

        // After the last edge lands, so the dependency graph the carry-over
        // reads is the complete one, and before the request digest, so a
        // checkpoint authenticates the summaries it would replay.
        let phase = PhaseClock::start(timings, &artifact, "carryover");
        let owed = crate::carryover::owed(
            &prior_nodes,
            &prior_edges,
            &cs.nodes,
            &cs.edges,
            same_candidate_checkpoint.is_some(),
        );
        let carried = crate::carryover::carry(&prior_nodes, &mut cs.nodes, &owed.summaries);
        phase.finish(owed.summaries.len());
        if carried.summaries_carried > 0 || carried.summaries_invalidated > 0 {
            tracing::info!(
                artifact = %artifact,
                summaries_carried = carried.summaries_carried,
                summaries_invalidated = carried.summaries_invalidated,
                "re-ingest carried unchanged summaries forward"
            );
        }
        // A kept row keeps the vectors it was given, so a row is kept only
        // when the base's vectors were made under this very declaration. The
        // base's is read from its own finalized receipt; a retry of this
        // candidate reads the one its first attempt compared against, so it
        // keeps the same rows and its digest matches.
        let declaration = checkpoint_receipt::Declaration {
            embedding: match (self.content_embedding.as_ref(), self.structural_only) {
                (Some(runtime), false) => checkpoint_receipt::EmbeddingDeclaration::Model {
                    model: runtime.model().to_owned(),
                    dimension: runtime.dimension().get(),
                },
                _ => checkpoint_receipt::EmbeddingDeclaration::Vectorless,
            },
            rules: embedding_rules.clone(),
        };
        let kept_against = match same_candidate_checkpoint {
            Some(retried) => checkpoint_receipt::decode_seed(&retried.receipt_seed)
                .ok()
                .and_then(|seed| seed.kept_against),
            None => checkpoint_receipt::finalized_base_seed(checkpoint.as_ref(), head)
                .map(|seed| seed.declaration())
                .filter(|declared| {
                    declared.embedding != checkpoint_receipt::EmbeddingDeclaration::Unrecorded
                }),
        };
        // On the carry-over's rows, so every node that changed, and every one
        // whose summary is owed, gets a new generation. A node owing a first
        // summary is not named, so it keeps its row unless its file is restated
        // or its row differs. Before the embedding plan is final and before the
        // digest, so neither covers a row left open.
        let phase = PhaseClock::start(timings, &artifact, "unchanged");
        let keeps = kept_against
            .as_ref()
            .is_some_and(|base| base.keeps_vectors_under(&declaration));
        let mut restated = owed.rows;
        // A kept row keeps its open vector, so a row whose kind is never
        // embedded is kept only when it holds none. The store is asked about
        // those rows alone, as they stood at the base, so a retry of this
        // candidate decides the same way.
        if keeps && let (Some(index), Some(at)) = (self.storage.vector(), request_base) {
            let asked = crate::unchanged::never_embedded_with_open_rows(&cs.nodes, &prior_nodes);
            if !asked.is_empty() {
                restated.extend(
                    index
                        .vectors_open_at(&Scope::Artifact(artifact.clone()), &asked, at)
                        .await
                        .map_err(IngestError::ReadCheckpointBase)?,
                );
            }
        }
        let unchanged = if keeps {
            crate::unchanged::keep_unchanged_for_candidate(
                &mut cs,
                &prior_nodes,
                &prior_edges,
                &restated,
                version,
                same_candidate_checkpoint.is_some(),
            )
        } else {
            if !prior_nodes.is_empty() {
                tracing::info!(
                    artifact = %artifact,
                    "re-ingest restates every row: the base's vectors were made under \
                     another embedding declaration, or under one it did not record"
                );
            }
            crate::report::UnchangedReport::default()
        };
        drop(restated);
        drop(prior_edges);
        phase.finish(usize::try_from(unchanged.nodes).unwrap_or(usize::MAX));
        if unchanged.nodes > 0 {
            tracing::info!(
                artifact = %artifact,
                files = unchanged.files,
                nodes = unchanged.nodes,
                edges = unchanged.edges,
                "re-ingest left identical rows open instead of rewriting them"
            );
            // A kept node keeps its open vector; only what is written is
            // embedded.
            prepared = prepare(&cs.scope, &cs.nodes)?;
        }
        // A summary is always embedded, so a carried one owes a vector exactly
        // as eligible content does: no declaration is invalid input, and an
        // over-cap summary refuses before the content batch is paid for.
        let carried_vectors = crate::carryover::carried_summaries(&cs.nodes);
        match self.content_embedding.as_ref() {
            None if !carried_vectors.is_empty() => {
                return Err(IngestError::MissingEmbeddingDeclaration {
                    eligible_nodes: carried_vectors.len(),
                });
            }
            None => {}
            Some(runtime) => crate::carryover::refuse_carried_over_cap_preflight(
                runtime,
                &carried_vectors,
                &embedding_logical_run_id(&artifact, version),
            )
            .map_err(|source| IngestError::EmbeddingAfterReconcile {
                reconcile: Box::new(reconcile.clone()),
                source: EmbeddingExecutionError::Preflight(Box::new(source)),
            })?,
        }

        let expected_base = request_base;
        let digest_phase = PhaseClock::start(timings, &artifact, "digest");
        // Mutation epoch is deliberately NOT part of logical request identity.
        // It is a first-physical-application concurrency precondition: an exact
        // retry of an Applied/Finalized winner may observe a later epoch and must
        // still replay the retained request digest and receipt.
        let request = request_digest(RequestDigestInput {
            artifact: &artifact,
            expected_base,
            candidate: version,
            publication_mapping: publication_mapping.as_ref(),
            changes: &cs,
            embedding: match (self.content_embedding.as_ref(), prepared.as_ref()) {
                (None, None) => EmbeddingRequest::Vectorless {
                    nodes_seen: cs.nodes.len(),
                },
                (Some(runtime), Some(prepared)) => {
                    EmbeddingRequest::Configured { runtime, prepared }
                }
                _ => unreachable!("embedding runtime and prepared batch stay paired"),
            },
        })
        .map_err(|source| IngestError::CheckpointDigest {
            detail: source.to_string(),
        })?;
        let request = bind_operation_identity(request, operation_identity);
        digest_phase.finish(cs.nodes.len());

        if let Some(checkpoint) = same_candidate_checkpoint {
            if checkpoint.request_digest != request {
                let source = StorageError::IngestDigestConflict {
                    artifact: artifact.clone(),
                    candidate: version.value(),
                    expected_digest: checkpoint.request_digest.clone(),
                    actual_digest: request,
                };
                if checkpoint.state == IngestCheckpointState::Applied {
                    return Err(IngestError::InterruptedConflict {
                        source,
                        remedy: hylla_storage::error::abandon_ingest_remedy(
                            &artifact,
                            version.value(),
                        ),
                    });
                }
                return Err(IngestError::CheckpointApply(source));
            }
            Self::validate_checkpoint_payload(checkpoint)?;
            if checkpoint.state == IngestCheckpointState::Finalized {
                return Self::decode_finalized_checkpoint(checkpoint);
            }
            return self
                .finalize_checkpoint_report(
                    &artifact,
                    version,
                    publication_mapping.clone(),
                    &request,
                    checkpoint,
                    artifact_label(left_out),
                )
                .await;
        }

        let (writes, embedding_seed) = match (self.content_embedding.as_ref(), prepared) {
            (None, None) => (
                Vec::new(),
                EmbeddingReceiptSeed::vectorless(
                    u64::try_from(cs.nodes.len())
                        .expect("usize node count fits the stable u64 wire width"),
                ),
            ),
            (Some(runtime), Some(prepared)) => {
                // A written node whose input is its base row's copies that
                // row's content vector instead of asking the provider again.
                // Only the named ids are read, as they stood at the base, and
                // only when the base's vectors were made under this very
                // declaration.
                let reused = match (keeps, self.storage.vector(), request_base) {
                    (true, Some(index), Some(at)) => {
                        let ids = prepared.inputs().iter().map(|i| i.target().node_id());
                        let asked = crate::content_reuse::candidates(ids, &cs.nodes, &prior_nodes);
                        if asked.is_empty() {
                            HashMap::new()
                        } else {
                            crate::content_reuse::reusable(
                                index
                                    .open_vectors_at(
                                        prepared.scope(),
                                        hylla_model::EmbeddingFacet::Content,
                                        &asked,
                                        at,
                                    )
                                    .await
                                    .map_err(IngestError::ReadCheckpointBase)?,
                                &prior_nodes,
                                usize::try_from(prepared.dimension().get())
                                    .expect("configured u32 dimension fits usize"),
                            )
                        }
                    }
                    _ => HashMap::new(),
                };
                let inputs: Vec<&str> = prepared
                    .inputs()
                    .iter()
                    .filter(|input| !reused.contains_key(input.target().node_id()))
                    .map(|input| input.text())
                    .collect();
                let phase = PhaseClock::start(timings, &artifact, "embed");
                let fresh = hylla_llm::guard_embed(
                    runtime.embedder().as_ref(),
                    &inputs,
                    runtime.guard(),
                    |text| runtime.token_counter().count(text),
                )
                .await
                .map_err(|source| IngestError::EmbeddingAfterReconcile {
                    reconcile: Box::new(reconcile.clone()),
                    source: EmbeddingExecutionError::Provider(Box::new(source)),
                })?;
                phase.finish(inputs.len());
                let outcomes = crate::content_reuse::merge(
                    prepared.inputs().iter().map(|i| i.target().node_id()),
                    reused,
                    fresh,
                )
                .map_err(|source| IngestError::EmbeddingAfterReconcile {
                    reconcile: Box::new(reconcile.clone()),
                    source: EmbeddingExecutionError::Lower(Box::new(source)),
                })?;
                let plan = lower_content_outcomes(
                    prepared,
                    outcomes,
                    runtime.fallback(),
                    runtime.model(),
                    embedding_logical_run_id(&artifact, version),
                )
                .map_err(|source| IngestError::EmbeddingAfterReconcile {
                    reconcile: Box::new(reconcile.clone()),
                    source: EmbeddingExecutionError::Lower(Box::new(source)),
                })?;
                let (_scope, writes, fallback_events, preparation_report) = plan.into_parts();
                // The provider is the authority the local counter can disagree
                // with; an offender it isolates is refused exactly like one the
                // preflight caught, never parked as a terminal row.
                if !fallback_events.is_empty() {
                    return Err(IngestError::EmbeddingAfterReconcile {
                        reconcile: Box::new(reconcile.clone()),
                        source: EmbeddingExecutionError::Lower(Box::new(
                            EmbeddingLowerError::OverCapRefused {
                                events: fallback_events,
                            },
                        )),
                    });
                }
                let seed = EmbeddingReceiptSeed::completed(&preparation_report, &fallback_events)
                    .map_err(|source| IngestError::EmbeddingAfterReconcile {
                    reconcile: Box::new(reconcile.clone()),
                    source: EmbeddingExecutionError::Report(Box::new(source)),
                })?;
                let mut writes = writes;
                let carried = carried_vectors;
                if !carried.is_empty() {
                    let texts: Vec<&str> = carried.iter().map(|c| c.text()).collect();
                    let phase = PhaseClock::start(timings, &artifact, "embed.carried");
                    let outcomes = hylla_llm::guard_embed(
                        runtime.embedder().as_ref(),
                        &texts,
                        runtime.guard(),
                        |text| runtime.token_counter().count(text),
                    )
                    .await
                    .map_err(|source| {
                        IngestError::EmbeddingAfterReconcile {
                            reconcile: Box::new(reconcile.clone()),
                            source: EmbeddingExecutionError::Provider(Box::new(source)),
                        }
                    })?;
                    phase.finish(texts.len());
                    writes.extend(
                        crate::carryover::lower_carried_summaries(
                            carried,
                            outcomes,
                            runtime.dimension(),
                            runtime.fallback(),
                            runtime.model(),
                            &embedding_logical_run_id(&artifact, version),
                        )
                        .map_err(|source| {
                            IngestError::EmbeddingAfterReconcile {
                                reconcile: Box::new(reconcile.clone()),
                                source: EmbeddingExecutionError::Lower(Box::new(source)),
                            }
                        })?,
                    );
                }
                (writes, seed)
            }
            _ => unreachable!("embedding runtime and prepared batch stay paired"),
        };

        if cancel.is_cancelled() {
            return Err(IngestError::CancelledAfterReconcile { reconcile });
        }

        let seed = ReceiptSeed {
            embedding_rules,
            files_walked: u64::try_from(walked.len())
                .expect("usize file count fits stable u64 wire width"),
            files_ingested,
            // A file that cannot be built refuses the ingest instead.
            files_skipped: 0,
            skipped: Vec::new(),
            blobs_stored,
            reconcile,
            unserved_languages,
            servers_without_ready_signal,
            implements_gaps,
            declared_body_gaps,
            call_hierarchy_gaps,
            call_gap_kinds,
            unnamed_calls,
            re_export_gaps,
            lockfile_dependencies,
            skip_list: SkipListReport {
                declared: Some(Box::new(self.skip_list.clone())),
            },
            embedding: embedding_seed,
            content_splits,
            carried_summary_vectors: u64::try_from(
                writes
                    .iter()
                    .filter(|w| w.facet == hylla_storage::EmbeddingFacet::Summary)
                    .count(),
            )
            .expect("usize write count fits stable u64 wire width"),
            unresolved_imports,
            unchanged,
            doc_links,
            embedding_declaration: declaration.embedding,
            kept_against,
            gap_files,
        };
        let receipt_seed = encode_seed(&seed).map_err(|source| IngestError::CheckpointReceipt {
            detail: source.to_string(),
        })?;
        let write = write_digest(
            &request,
            &writes,
            INGEST_RECEIPT_PAYLOAD_VERSION,
            &receipt_seed,
        )
        .map_err(|source| IngestError::CheckpointDigest {
            detail: source.to_string(),
        })?;
        let applying = cs.nodes.len();
        #[cfg(test)]
        self.run_test_injection(TestInjectAt::BeforeCandidateApply)
            .await;
        let phase = PhaseClock::start(timings, &artifact, "apply");
        let outcome = self
            .storage
            .apply_ingest_candidate(IngestCandidateApply {
                artifact: artifact.clone(),
                expected_base,
                expected_mutation_epoch,
                candidate: version,
                publication_mapping: publication_mapping.clone(),
                request_digest: request.clone(),
                write_digest: write,
                changes: cs,
                embeddings: writes,
                payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
                receipt_seed,
            })
            .await
            .map_err(|error| match error {
                // An edit that landed after the up-front check: the same
                // refusal, found under the write lock instead.
                StorageError::IngestWorkingStateDrift {
                    artifact,
                    rows,
                    band,
                } => IngestError::EditSessionOpen(EditSessionOpen {
                    artifact,
                    band,
                    row_count: rows,
                }),
                other => IngestError::CheckpointApply(other),
            })?;
        phase.finish(applying);

        Self::validate_checkpoint_payload(&outcome.checkpoint)?;
        if outcome.checkpoint.state == IngestCheckpointState::Finalized {
            return Self::decode_finalized_checkpoint(&outcome.checkpoint);
        }
        #[cfg(test)]
        if outcome.newly_applied
            && self
                .stop_after_candidate_apply_once
                .swap(false, Ordering::AcqRel)
        {
            return Err(IngestError::TestStopAfterCandidateApply);
        }

        self.finalize_checkpoint_report(
            &artifact,
            version,
            publication_mapping,
            &request,
            &outcome.checkpoint,
            artifact_label(left_out),
        )
        .await
    }

    fn validate_checkpoint_payload(
        checkpoint: &IngestCheckpoint,
    ) -> Result<(), IngestError<L::Error>> {
        if checkpoint.payload_version != INGEST_RECEIPT_PAYLOAD_VERSION {
            return Err(IngestError::CheckpointReceipt {
                detail: format!(
                    "unsupported stored payload version {}; expected {}",
                    checkpoint.payload_version, INGEST_RECEIPT_PAYLOAD_VERSION
                ),
            });
        }
        Ok(())
    }

    fn decode_finalized_checkpoint(
        checkpoint: &IngestCheckpoint,
    ) -> Result<IngestReport, IngestError<L::Error>> {
        let bytes =
            checkpoint
                .result_receipt
                .as_deref()
                .ok_or_else(|| IngestError::CheckpointReceipt {
                    detail: "finalized checkpoint has no result receipt".to_owned(),
                })?;
        decode_result(bytes).map_err(|source| IngestError::CheckpointReceipt {
            detail: source.to_string(),
        })
    }

    async fn finalize_checkpoint_report(
        &self,
        artifact: &ArtifactRef,
        candidate: Snapshot,
        publication_mapping: Option<SnapshotVersion>,
        request_digest: &hylla_storage::IngestDigest,
        checkpoint: &IngestCheckpoint,
        split_label: Option<hylla_model::SplitLabel>,
    ) -> Result<IngestReport, IngestError<L::Error>> {
        let seed = decode_seed(&checkpoint.receipt_seed).map_err(|source| {
            IngestError::CheckpointReceipt {
                detail: source.to_string(),
            }
        })?;
        let report = assemble_report(seed, checkpoint.apply_report, checkpoint.embedding_report)
            .map_err(|source| IngestError::CheckpointReceipt {
                detail: source.to_string(),
            })?;
        let result_receipt =
            encode_result(&report).map_err(|source| IngestError::CheckpointReceipt {
                detail: source.to_string(),
            })?;
        let finalized = self
            .storage
            .finalize_ingest_candidate(IngestFinalize {
                artifact: artifact.clone(),
                candidate,
                publication_mapping,
                request_digest: request_digest.clone(),
                payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
                result_receipt,
                split_label,
                structural_only: self.structural_only,
            })
            .await
            .map_err(IngestError::CheckpointFinalize)?;
        Self::validate_checkpoint_payload(&finalized.checkpoint)?;
        Self::decode_finalized_checkpoint(&finalized.checkpoint)
    }
}

/// The refusal for what a walk refused: a single kind as its own variant, so
/// a caller branching on it is unchanged; several as one [`IngestError::Refused`]
/// naming all of them.
fn refused_error<E: std::error::Error + Send + Sync + 'static>(
    refused: crate::unparseable::Refused,
) -> IngestError<E> {
    use crate::unparseable::Refused;
    match refused {
        Refused {
            unparseable: Some(u),
            unsupported_language: None,
            ref unserved,
            ..
        } if unserved.is_empty() => IngestError::Unparseable(u),
        Refused {
            unparseable: None,
            unsupported_language: Some(u),
            ref unserved,
            ..
        } if unserved.is_empty() => IngestError::UnsupportedLanguage(u),
        Refused {
            unparseable: None,
            unsupported_language: None,
            mut unserved,
            ..
        } if unserved.len() == 1 => IngestError::LanguageServerSession(
            LanguageServerSessionError::LayoutUnserved(unserved.remove(0)),
        ),
        several => IngestError::Refused(Box::new(several)),
    }
}

/// The servers the walk's files need, and the session they start in when
/// any is needed.
struct ServerPlan {
    detected: Vec<DetectedServer>,
    projects: crate::lsp::detect::ProjectDirs,
    session: Option<ServerSession>,
}

/// What a language-server session declares, checked before any server starts.
struct ServerSession {
    key: SessionKey,
    workspace_root: Utf8PathBuf,
    bounds: crate::SessionBounds,
    policy: crate::SessionPoolPolicy,
}

/// What one ingest's server start needs, owned, so it runs beside the ingest.
struct ServerStartPlan {
    pool: Arc<LspSessionPool>,
    session: ServerSession,
    source: Arc<SourceTree>,
    detected: Vec<DetectedServer>,
    projects: crate::lsp::detect::ProjectDirs,
    trace: Option<Arc<dyn RequestTraceSink>>,
    #[cfg(test)]
    ended: tokio::sync::watch::Sender<bool>,
}

type StartOutcome = (
    Result<SessionLease, LanguageServerSessionError>,
    std::time::Duration,
);

/// One ingest's language-server start, running beside its parse.
struct ServerStart {
    servers: usize,
    task: tokio::task::JoinHandle<StartOutcome>,
}

impl ServerStart {
    /// Starts the servers on the blocking pool. The workspace copy, its
    /// canonical paths and a warm entry's resync are plain file work, kept
    /// off the runtime's threads. The start's own requests run by `block_on`
    /// on the runtime: on a multi-threaded runtime, as ingests run, they move
    /// beside the parse; on a single-threaded one, as many tests run, they
    /// move only while the runtime's one thread waits. Its time counts from
    /// here, so it includes any wait for a blocking thread.
    fn spawn(artifact: &ArtifactRef, plan: ServerStartPlan) -> Self {
        tracing::info!(artifact = %artifact, phase = "lsp.start", "ingest phase started");
        let servers = plan.detected.len();
        let runtime = tokio::runtime::Handle::current();
        let started = std::time::Instant::now();
        let task = tokio::task::spawn_blocking(move || {
            let ServerStartPlan {
                pool,
                session,
                source,
                detected,
                projects,
                trace,
                #[cfg(test)]
                ended,
            } = plan;
            let lease = runtime.block_on(pool.acquire_traced(
                session.key,
                &source,
                &session.workspace_root,
                &detected,
                session.bounds,
                session.policy,
                &projects,
                trace,
            ));
            #[cfg(test)]
            ended.send_replace(true);
            (lease, started.elapsed())
        });
        Self { servers, task }
    }

    /// Waits for the start to end and records its time. That time overlaps
    /// the phases run beside it, so the phases do not sum to the wall time. A
    /// start that panicked panics here, as an inline start would.
    async fn join(
        self,
        timings: &Timings,
        artifact: &ArtifactRef,
    ) -> Result<SessionLease, LanguageServerSessionError> {
        match self.ended(timings, artifact).await {
            Ok(lease) => lease,
            Err(error) => match error.try_into_panic() {
                Ok(panic) => std::panic::resume_unwind(panic),
                Err(error) => panic!("the language-server start task did not end: {error}"),
            },
        }
    }

    /// Ends a start beside an ingest that already failed. Its lease, if it
    /// got one, goes back for the pool. A start that failed or panicked is
    /// logged, never reported over the ingest's own error.
    async fn settle(self, timings: &Timings, artifact: &ArtifactRef) -> Option<SessionLease> {
        match self.ended(timings, artifact).await {
            Ok(Ok(lease)) => Some(lease),
            Ok(Err(error)) => {
                tracing::warn!(
                    artifact = %artifact,
                    %error,
                    "the language servers failed to start beside a failed ingest"
                );
                None
            }
            Err(error) => {
                tracing::warn!(
                    artifact = %artifact,
                    %error,
                    "the language-server start task ended without its outcome beside a failed ingest"
                );
                None
            }
        }
    }

    async fn ended(
        self,
        timings: &Timings,
        artifact: &ArtifactRef,
    ) -> Result<Result<SessionLease, LanguageServerSessionError>, tokio::task::JoinError> {
        let (lease, took) = self.task.await?;
        let elapsed_ms = u64::try_from(took.as_millis()).unwrap_or(u64::MAX);
        timings.record("lsp.start", elapsed_ms);
        tracing::info!(
            artifact = %artifact,
            phase = "lsp.start",
            items = self.servers,
            elapsed_ms,
            "ingest phase finished beside others: its time overlaps theirs"
        );
        Ok(lease)
    }
}

/// The request trace of a server start that begins before the run's trace
/// file exists. That file is made only once nothing before it can refuse the
/// ingest, so a refused ingest leaves none. The start's lines are held until
/// the file is attached, then written ahead of every later line; with no
/// file they are dropped.
#[derive(Default)]
struct DeferredTrace(std::sync::Mutex<Deferred>);

enum Deferred {
    Held(Vec<RequestTraceEvent>),
    Passed(Option<Arc<dyn RequestTraceSink>>),
}

impl Default for Deferred {
    fn default() -> Self {
        Self::Held(Vec::new())
    }
}

impl DeferredTrace {
    /// Writes the held lines to `trace`, then passes each later line straight
    /// on. The held lines wait for room in the trace's channel: they come in
    /// one burst, which can be larger than its declared capacity. Before the
    /// switch the channel drains, so the burst does not leave it full for the
    /// lines passed on, which never wait. Lines the start records meanwhile
    /// are held too, so the order stays the start's.
    async fn attach(&self, trace: &crate::lsp::trace::RunTrace) {
        loop {
            let held = {
                let mut state = self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                match &mut *state {
                    Deferred::Held(held) => std::mem::take(held),
                    Deferred::Passed(_) => return,
                }
            };
            if held.is_empty() {
                trace.wait_until_drained().await;
                let mut state = self
                    .0
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                if matches!(&*state, Deferred::Held(held) if held.is_empty()) {
                    *state = Deferred::Passed(trace.sink("lsp.start"));
                    return;
                }
            } else {
                trace.record_held("lsp.start", &held).await;
            }
        }
    }
}

impl RequestTraceSink for DeferredTrace {
    fn record(&self, event: &RequestTraceEvent) {
        let mut state = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match &mut *state {
            Deferred::Held(held) => held.push(event.clone()),
            Deferred::Passed(Some(sink)) => sink.record(event),
            Deferred::Passed(None) => {}
        }
    }
}

/// Logs one ingest phase at its start and its end. A large ingest spends
/// minutes to hours in single phases, and with no signal a long phase reads
/// exactly like a hang, so a stall report could never name where the time went.
struct PhaseClock<'t> {
    timings: &'t Timings,
    artifact: String,
    phase: &'static str,
    started: std::time::Instant,
    recorded: bool,
}

impl<'t> PhaseClock<'t> {
    fn start(timings: &'t Timings, artifact: &ArtifactRef, phase: &'static str) -> Self {
        let artifact = artifact.to_string();
        timings.log_files(phase);
        tracing::info!(artifact = %artifact, phase, "ingest phase started");
        Self {
            timings,
            artifact,
            phase,
            started: std::time::Instant::now(),
            recorded: false,
        }
    }

    /// `items` is the phase's own output count, so a finished phase can be
    /// told from one that finished having done nothing.
    fn finish(mut self, items: usize) {
        let elapsed_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
        self.timings.record(self.phase, elapsed_ms);
        self.recorded = true;
        tracing::info!(
            artifact = %self.artifact,
            phase = self.phase,
            items,
            elapsed_ms,
            "ingest phase finished"
        );
    }

    /// Ends the phase `before`, which held this phase's first `head` of wall
    /// time: recorded as `before` for that span, and this phase keeps the
    /// rest, so the two sum to the wall time and neither is counted twice.
    fn end_head(&mut self, before: &'static str, head: std::time::Duration) {
        let elapsed = self.started.elapsed();
        let head = head.min(elapsed);
        let ms = |d: std::time::Duration| u64::try_from(d.as_millis()).unwrap_or(u64::MAX);
        self.timings.record(before, ms(head));
        tracing::info!(
            artifact = %self.artifact,
            phase = before,
            elapsed_ms = ms(head),
            "ingest phase finished"
        );
        self.started += head;
    }
}

/// Records the language-server passes' time: first the warm-up, the head of
/// `passes`, though a fast session may end a pass before the last server is
/// ready; then each pass in the order it ended, as the passes' `Asked::spans`
/// lists them, with its edge count when the fold gave one; then `passes`
/// itself, finished only when the fold succeeded.
fn record_passes(
    mut passes: PhaseClock<'_>,
    warm_up: std::time::Duration,
    spans: &[(usize, std::time::Duration)],
    counts: Option<[usize; 5]>,
) {
    passes.end_head("lsp.warmup", warm_up);
    for &(at, span) in spans {
        let phase = lsp_passes::PASSES[at];
        let elapsed_ms = u64::try_from(span.as_millis()).unwrap_or(u64::MAX);
        // Each pass ran beside the others: its time overlaps theirs, so it is
        // listed with every phase but summed into no total.
        passes.timings.record(phase, elapsed_ms);
        match counts {
            Some(counts) => tracing::info!(
                artifact = %passes.artifact,
                phase,
                items = counts[at],
                elapsed_ms,
                "ingest phase finished beside others: its time overlaps theirs and is in no total"
            ),
            None => tracing::info!(
                artifact = %passes.artifact,
                phase,
                elapsed_ms,
                "ingest phase ended beside others, in a run whose passes failed: its time \
                 overlaps theirs and is in no total"
            ),
        }
    }
    if let Some(counts) = counts {
        passes.finish(counts.iter().sum());
    }
}

impl Drop for PhaseClock<'_> {
    fn drop(&mut self) {
        if !self.recorded {
            let elapsed_ms = u64::try_from(self.started.elapsed().as_millis()).unwrap_or(u64::MAX);
            self.timings.record(self.phase, elapsed_ms);
            tracing::info!(
                artifact = %self.artifact,
                phase = self.phase,
                elapsed_ms,
                "ingest phase ended before completion"
            );
        }
    }
}

/// Every phase one ingest entered, and how long each took.
///
/// Language-server time is reported apart from the structural work: a cold
/// server's start and warm-up is the server loading its own project, not
/// Hylla building the graph, and a total that hid it in one number would make
/// neither honest.
#[derive(Default)]
struct Timings {
    phases: std::sync::Mutex<Vec<(&'static str, u64)>>,
    corpus_file: Option<Utf8PathBuf>,
}

fn file_facts(path: &Utf8Path) -> String {
    let metadata = match std::fs::metadata(path) {
        Ok(metadata) => metadata,
        Err(error) => return format!("{:?}", error.kind()),
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        format!(
            "dev:{} ino:{} len:{}",
            metadata.dev(),
            metadata.ino(),
            metadata.len()
        )
    }
    #[cfg(not(unix))]
    format!("len:{}", metadata.len())
}

impl Timings {
    // Observe directory entries without opening another handle to a locked file.
    // They can differ from the files already open if a name was replaced.
    fn log_files(&self, phase: &'static str) {
        let Some(path) = &self.corpus_file else {
            return;
        };
        tracing::info!(
            phase,
            graph = %file_facts(path),
            wal = %file_facts(Utf8Path::new(&format!("{path}-wal"))),
            shm = %file_facts(Utf8Path::new(&format!("{path}-shm"))),
            "ingest file facts"
        );
    }

    fn record(&self, phase: &'static str, elapsed_ms: u64) {
        self.phases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push((phase, elapsed_ms));
    }

    /// The phases summed into what they spent time on.
    fn summary(&self) -> TimingSummary {
        let phases = self
            .phases
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        let mut summary = TimingSummary::default();
        for &(phase, ms) in &phases {
            let bucket = match phase {
                "lsp.start" => &mut summary.lsp_start_ms,
                "lsp.warmup" => &mut summary.lsp_warmup_ms,
                p if lsp_passes::PASSES.contains(&p) => continue,
                p if p.starts_with("lsp.") => &mut summary.lsp_queries_ms,
                p if p.starts_with("embed") && p != "embedding.plan" => &mut summary.embedding_ms,
                _ => &mut summary.structural_ms,
            };
            *bucket += ms;
        }
        summary.phases = phases;
        summary
    }

    fn log(&self, artifact: &ArtifactRef, succeeded: bool) {
        let summary = self.summary();
        tracing::info!(
            artifact = %artifact,
            succeeded,
            structural_ms = summary.structural_ms,
            lsp_start_ms = summary.lsp_start_ms,
            lsp_warmup_ms = summary.lsp_warmup_ms,
            lsp_queries_ms = summary.lsp_queries_ms,
            embedding_ms = summary.embedding_ms,
            phases = ?summary.phases,
            "ingest timings"
        );
    }
}

/// [`Timings`] summed by what the time went to.
#[derive(Debug, Default, PartialEq, Eq)]
struct TimingSummary {
    /// Walk, parse, gate, assembly and apply: Hylla's own work.
    structural_ms: u64,
    /// Starting each server and completing its handshake. The start runs
    /// beside the parse and the documents, so this time overlaps
    /// `structural_ms`.
    lsp_start_ms: u64,
    /// Waiting for each server to load its project.
    lsp_warmup_ms: u64,
    /// Every server pass's questions, once the servers were ready: the wall
    /// time of `lsp.passes`, never the sum of the passes, which overlap.
    lsp_queries_ms: u64,
    /// Embedding provider calls.
    embedding_ms: u64,
    /// Every phase, in the order it ended. A language-server pass no session
    /// asked is listed at zero, after the passes that ran.
    phases: Vec<(&'static str, u64)>,
}

/// How much of a text-route file the screen reads before it decides whether
/// to read the rest: enough for [`crate::not_read::holds_private_key`] and to
/// tell a binary from text.
const TEXT_HEAD_BYTES: usize = 8 * 1024;

/// The most screened plain-text bytes held for the build at once. A file past
/// it is read again by the build, which checks those bytes as the screen did.
/// Under the plain-text size limit the screen holds at most this plus the one
/// file it is reading, and the build drops each file's bytes once it is built.
const HELD_TEXT_BUDGET: usize = 64 * 1024 * 1024;

/// What bounds the text screen's reads of plain-text files.
#[derive(Debug, Clone, Copy)]
struct TextLimits {
    /// Bytes above which a plain-text file is left out unread
    /// (`ingest.skip.plain_text_max_bytes`).
    max_bytes: u64,
    /// The most screened bytes held for the build at once.
    held_budget: usize,
}

/// What the one read of every text-route file before the build found.
#[derive(Debug, Default)]
struct TextScreen {
    /// The walked files the build goes on with, in walk order.
    kept: Vec<WalkedFile>,
    /// The screened bytes of each kept file, by its index in `kept`, so the
    /// build does not read it again: a plain-text file's while the held total
    /// stays within [`TextLimits::held_budget`], else `None`, as for every
    /// other route.
    held: Vec<Option<Vec<u8>>>,
    /// Plain-text files never read in, each with the reason the report names.
    left_out: Vec<(crate::not_read::NotReadReason, Utf8PathBuf)>,
    /// Text-route files that are not what their route builds, in walk order.
    failures: Vec<crate::builder::plain::TextRouteError>,
}

/// Reads every text-route file and sorts it. A plain-text file's size comes
/// first, from its metadata: one over [`TextLimits::max_bytes`] is left out
/// and never read. Then its first [`TEXT_HEAD_BYTES`] are read: one whose
/// head holds a private key, is not UTF-8 or holds a NUL byte is left out with
/// its reason and never read whole, so a large binary costs one small read. A
/// plain-text file longer than its head is then read whole once, and one whose
/// whole bytes hold a private key, are not text or are over the limit is left
/// out too, so nothing of a key anywhere in the file reaches a node, the
/// keyword index or an embedding. The bytes of a kept plain-text file are held
/// for the build, within [`TextLimits::held_budget`]. A JSONL file or an env
/// template is read whole once, with no head read. Every other text-route file
/// is checked from those bytes exactly as the build will check it: one JSON
/// value per `.jsonl` line, an assignment, comment or blank on every env
/// template line, and no character longer than the split size in a plain-text
/// file. Every failure is named, not just the first. A file of any
/// other route is not read.
///
/// It reads the disk: call it on a blocking task.
fn screen_text_routes(
    files: Vec<WalkedFile>,
    size_of: impl Fn(&Utf8Path) -> std::io::Result<u64>,
    read_head: impl Fn(&Utf8Path, usize) -> std::io::Result<Vec<u8>>,
    read: impl Fn(&Utf8Path) -> std::io::Result<Vec<u8>>,
    split_size: crate::split::SplitSize,
    limits: TextLimits,
) -> Result<TextScreen, (Utf8PathBuf, std::io::Error)> {
    use crate::builder::plain::{dotenv_entries, jsonl_records, plain_text_pieces};
    use crate::not_read::{NotReadReason, holds_private_key};
    let mut screen = TextScreen {
        kept: Vec::with_capacity(files.len()),
        held: Vec::with_capacity(files.len()),
        ..TextScreen::default()
    };
    let mut held_total = 0usize;
    for file in files {
        if !matches!(
            file.route,
            Route::PlainText | Route::Jsonl | Route::EnvTemplate
        ) {
            screen.kept.push(file);
            screen.held.push(None);
            continue;
        }
        let read_whole = |path: &Utf8Path| read(path).map_err(|source| (path.to_owned(), source));
        let src = if file.route == Route::PlainText {
            let size = size_of(&file.path).map_err(|source| (file.path.clone(), source))?;
            if size > limits.max_bytes {
                tracing::warn!(
                    path = %file.path,
                    size,
                    limit = limits.max_bytes,
                    "plain-text file over the size limit `ingest.skip.plain_text_max_bytes`: not read"
                );
                screen
                    .left_out
                    .push((NotReadReason::OverSizeLimit, file.path));
                continue;
            }
            let head = read_head(&file.path, TEXT_HEAD_BYTES)
                .map_err(|source| (file.path.clone(), source))?;
            let whole = head.len() < TEXT_HEAD_BYTES;
            let left_out = if holds_private_key(&head) {
                Some(NotReadReason::KeyOrCertificate)
            } else if !head_is_text(&head, whole) {
                Some(NotReadReason::NotText)
            } else {
                None
            };
            if let Some(reason) = left_out {
                screen.left_out.push((reason, file.path));
                continue;
            }
            if whole {
                head
            } else {
                // The whole file, read again: a key past the head, cut by
                // it, or written since the head read is found here.
                let src = read_whole(&file.path)?;
                if let Some(reason) = plain_text_left_out(&src, limits.max_bytes) {
                    screen.left_out.push((reason, file.path));
                    continue;
                }
                src
            }
        } else {
            read_whole(&file.path)?
        };
        let checked = match file.route {
            Route::PlainText => plain_text_pieces(&file.path, &src, split_size).map(drop),
            Route::EnvTemplate => dotenv_entries(&file.path, &src).map(drop),
            _ => jsonl_records(&file.path, &src).map(drop),
        };
        if let Err(failure) = checked {
            screen.failures.push(failure);
        }
        let held = (file.route == Route::PlainText
            && held_total.saturating_add(src.len()) <= limits.held_budget)
            .then(|| {
                held_total += src.len();
                src
            });
        screen.kept.push(file);
        screen.held.push(held);
    }
    Ok(screen)
}

/// Whether a file's first bytes are text: no NUL byte, as git and ripgrep
/// tell a binary, and UTF-8 throughout, except that a head cut short of the
/// file's end may stop inside a character.
fn head_is_text(head: &[u8], whole: bool) -> bool {
    if head.contains(&0) {
        return false;
    }
    match std::str::from_utf8(head) {
        Ok(_) => true,
        Err(error) => !whole && error.error_len().is_none(),
    }
}

/// Why a plain-text file's whole bytes keep it out of the build, if they do:
/// a private key anywhere, more than `max_bytes`, or bytes that are not text.
fn plain_text_left_out(src: &[u8], max_bytes: u64) -> Option<crate::not_read::NotReadReason> {
    use crate::not_read::NotReadReason;
    if crate::not_read::holds_private_key(src) {
        Some(NotReadReason::KeyOrCertificate)
    } else if u64::try_from(src.len()).unwrap_or(u64::MAX) > max_bytes {
        Some(NotReadReason::OverSizeLimit)
    } else if src.contains(&0) || std::str::from_utf8(src).is_err() {
        Some(NotReadReason::NotText)
    } else {
        None
    }
}

/// The bytes the build hands [`runner::run_file`] for one kept file: the
/// screen's held bytes; else a plain-text file's, read and checked again by
/// [`reread_plain_text`]; else none, and the runner reads the file itself.
fn build_bytes(
    file: &WalkedFile,
    held: Option<Vec<u8>>,
    size_of: impl Fn(&Utf8Path) -> std::io::Result<u64>,
    read: impl Fn(&Utf8Path) -> std::io::Result<Vec<u8>>,
    max_bytes: u64,
) -> std::io::Result<Option<Vec<u8>>> {
    match (file.route, held) {
        (_, Some(src)) => Ok(Some(src)),
        (Route::PlainText, None) => {
            reread_plain_text(&file.path, size_of, read, max_bytes).map(Some)
        }
        (_, None) => Ok(None),
    }
}

/// A plain-text file's bytes for the build when the screen did not hold
/// them: read again, and checked as the screen checked them, since the file
/// may have changed since. A file that the screen would now leave out refuses
/// the ingest rather than reaching a node.
fn reread_plain_text(
    path: &Utf8Path,
    size_of: impl Fn(&Utf8Path) -> std::io::Result<u64>,
    read: impl Fn(&Utf8Path) -> std::io::Result<Vec<u8>>,
    max_bytes: u64,
) -> std::io::Result<Vec<u8>> {
    use crate::not_read::NotReadReason;
    let changed = |reason: NotReadReason| {
        std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            format!(
                "it changed since the text screen read it and is now left out as \"{}\"; nothing \
                 was ingested, so run the ingest again",
                reason.label()
            ),
        )
    };
    if size_of(path)? > max_bytes {
        return Err(changed(NotReadReason::OverSizeLimit));
    }
    let src = read(path)?;
    match plain_text_left_out(&src, max_bytes) {
        Some(reason) => Err(changed(reason)),
        None => Ok(src),
    }
}

/// What the walk kept out of the build, for the report.
#[derive(Default)]
struct LeftOut {
    ignored_by_call: u64,
    not_read: crate::not_read::NotRead,
    /// The plain-text split this call took, owed on every report it returns.
    plain_text: Option<crate::report::PlainTextReport>,
}

/// Whether a published node carries, or owes, a vector: a summary is always
/// embedded, and eligible content an embedding ingest wrote was
/// embedded or refused. Only a node a structural-only ingest wrote owes none.
fn carries_vectors(node: &hylla_model::Node) -> bool {
    let summarized = node.enrichment.as_ref().is_some_and(|e| {
        e.status == hylla_model::EnrichmentStatus::Enriched && !e.summary.is_empty()
    });
    let embedded_content = !node.core.structural_only
        && matches!(
            node.core.embedding_eligibility(),
            hylla_model::EmbeddingEligibility::Eligible
        );
    summarized || embedded_content
}

/// The split label the artifact's metadata carries after this ingest: the
/// plain-text split's when it took one, else none.
fn artifact_label(left_out: &LeftOut) -> Option<hylla_model::SplitLabel> {
    left_out
        .plain_text
        .as_ref()
        .map(crate::report::PlainTextReport::split_label)
}

/// One walked file's fully-built outcome, tagged with the path the serial
/// accumulator needs for the `ChangeSet` eviction list.
enum FileWork {
    /// Built into graph content (path kept for `evict_file_paths`).
    Built {
        path: Utf8PathBuf,
        out: FileBuildOutput,
    },
}

impl FileWork {
    fn from_outcome(path: &Utf8Path, outcome: FileOutcome) -> Self {
        match outcome {
            FileOutcome::Built(out) => FileWork::Built {
                path: path.to_owned(),
                out,
            },
        }
    }
}

/// What one bage file's parse and build yield: its graph content, the kinds
/// the plan gate checks, and the cross-file facts the server passes read.
type BageBuilt = (FileBuildOutput, MintedKinds, Option<FileFacts>);

/// One bage worker's per-file result: walk index, walked path and the
/// `Send`-safe outcome (no `DocLoader` type param),
/// reassembled in walk order on the single-writer edge.
type BageWorkerItem = (usize, Utf8PathBuf, Result<BageBuilt, BageBuildError>);

/// Reads one freshly assembled locator without depending on process CWD.
///
/// Locators are root-relative, so an absolute one is a builder defect and is
/// refused, never read. Parent traversal and paths which resolve outside
/// `repo` fail before the source bytes are read.
#[cfg(test)]
fn read_embedding_source(repo: &Utf8Path, path: &Utf8Path) -> std::io::Result<Vec<u8>> {
    SourceTree::dir(repo).read(path)
}

/// Retry-stable logical operation identity for fallback-event provenance.
///
/// Length prefixes make the artifact/branch tuple injective even when either
/// validated non-empty field itself contains `:` or `@`. Repeating the same
/// artifact snapshot intentionally repeats this ID: it is a logical ingest ID,
/// not a physical provider-attempt ID.
fn embedding_logical_run_id(artifact: &ArtifactRef, version: Snapshot) -> String {
    format!(
        "ingest:v1:{}:{}:{}:{}:{}",
        artifact.artifact_id.len(),
        artifact.artifact_id,
        artifact.branch.len(),
        artifact.branch,
        version.value()
    )
}

/// Every file path the open `prior` rows hold — a file root or a located row —
/// that this branch ingest has nothing for, in path order.
///
/// Eviction is by path, and a re-ingest names only the paths it walked, so a
/// file that left the ingest would otherwise keep its rows open forever. Every
/// row this ingest builds is in `nodes` — walked files, build surfaces,
/// containers — so a path neither `walked` nor any of them holds is one it has
/// nothing for. The scope is the whole artifact by the caller's choice: a
/// branch's committed tree is all of the artifact.
fn vanished_paths(
    artifact: &ArtifactRef,
    prior: &HashMap<NodeId, Node>,
    nodes: &[Node],
    walked: &[Utf8PathBuf],
) -> Vec<Utf8PathBuf> {
    use crate::evict_inventory::{self as inventory, EvictionScope};

    let mut still_seen = walked.to_vec();
    still_seen.extend(inventory::located_paths_in(nodes));
    still_seen.extend(
        inventory::file_roots_in(artifact, nodes)
            .kinds
            .into_iter()
            .flat_map(|kind| kind.paths),
    );
    inventory::vanished_paths(
        &inventory::file_roots_in(artifact, prior.values()),
        &inventory::located_paths_in(prior.values()),
        &EvictionScope::WholeArtifact,
        &still_seen,
    )
    .expect("the whole-artifact scope names no subtree root to refuse")
}

/// The id path under the artifact of every open `prior` `deps.Package` row
/// this branch ingest does not state again, in id order.
///
/// A package row has no locator and its id holds its version, so no file's
/// eviction reaches it: a version bump or a removed package would keep its
/// row and its `depends_on` edges open forever. A branch ingest reads every
/// lock file of the branch again, so a package no lock file states now is
/// gone. Its id path is evicted as a file path is: the store's id arm closes
/// exactly that row, and every edge incident to it, a finding's `flags` edge
/// too. A package some lock file still states is not named, so two lock files
/// never close each other's packages and an unchanged package keeps its row.
///
/// A row is a package by its kind, so a tracked file under a folder named as
/// the package id segment is never taken for one.
///
/// A lock file the reader refused stated nothing we could read, not nothing.
/// No package row names the lock file it came from, only its ecosystem, so
/// no package of an ecosystem in `unread_ecosystems` is named: a package
/// another lock file of that ecosystem dropped stays open until the refused
/// one reads again.
fn vanished_packages(
    artifact: &ArtifactRef,
    prior: &HashMap<NodeId, Node>,
    nodes: &[Node],
    unread_ecosystems: &BTreeSet<&str>,
) -> Vec<Utf8PathBuf> {
    let under_artifact = format!("{}/", hylla_model::NodeIdBuilder::new(artifact).build());
    let stated: HashSet<&NodeId> = nodes.iter().map(|node| &node.core.id).collect();
    let read_package = |kind: &str| {
        kind.strip_prefix(hylla_deps::DEP_PACKAGE_KIND)
            .and_then(|rest| rest.strip_prefix('.'))
            .is_some_and(|ecosystem| !unread_ecosystems.contains(ecosystem))
    };
    let mut gone: Vec<Utf8PathBuf> = prior
        .values()
        .filter(|row| row.version.is_open() && read_package(&row.core.kind))
        .filter(|row| !stated.contains(&row.core.id))
        .filter_map(|row| row.core.id.as_str().strip_prefix(&under_artifact))
        .map(Utf8PathBuf::from)
        .collect();
    gone.sort();
    gone
}

/// Whether this ingest can identify gaps for the whole artifact.
fn can_record_gap_files(
    has_lease: bool,
    servers_have_signals: bool,
    all_languages_served: bool,
    whole_tree: bool,
    implements_complete: bool,
) -> bool {
    has_lease && servers_have_signals && all_languages_served && whole_tree && implements_complete
}

/// Walked languages that lost cross-file edges to a missing server, with their
/// walked file counts, sorted by language.
///
/// A language whose own declaration says it needs no server (`requires_server:
/// false`) has nothing for a server to resolve across files — json, markdown,
/// the grammar-free `text` fallback — so it is EXEMPT: it lost nothing, and
/// reporting it would bury the one language that did. The exemption reads the
/// declaration, never a list of names here, so a language declared later is
/// exempt the day its row ships and nobody has to remember this function.
///
/// An UNDECLARED language reaches here only as a document or config format
/// under an empty declaration — undeclared code always refuses as
/// [`IngestError::UnsupportedLanguage`] — and is reported: nobody has said
/// whether it has cross-file edges to lose. A language declared as REQUIRING a
/// server never reaches here with none — `detect` refuses that ingest.
fn unserved_languages(
    walked: &[walker::WalkedFile],
    detected: &[DetectedServer],
    servers: &LanguageServers,
) -> Vec<UnservedLanguage> {
    let served: BTreeSet<String> = detected
        .iter()
        .map(|d| d.language.to_ascii_lowercase())
        .collect();
    let mut counts: BTreeMap<String, u64> = BTreeMap::new();
    for file in walked {
        let Route::Bage(lang) = file.route else {
            continue;
        };
        let name = lang.name().to_ascii_lowercase();
        if served.contains(&name) || servers.declares_no_server(&name) {
            continue;
        }
        *counts.entry(name).or_default() += 1;
    }
    counts
        .into_iter()
        .map(|(language, files)| UnservedLanguage { language, files })
        .collect()
}

/// The queried servers whose declaration names no ready signal, in language
/// order. Read off the DECLARATION, never a list of server names, so a server
/// declared tomorrow is reported or not by what its own row says.
fn servers_without_ready_signal(detected: &[DetectedServer]) -> Vec<ServerWithoutReadySignal> {
    detected
        .iter()
        .filter(|d| d.server.ready_signals.is_empty())
        .map(|d| ServerWithoutReadySignal {
            language: d.language.clone(),
            command: d.server.command.clone(),
        })
        .collect()
}

impl<LE> From<PassError> for IngestError<LE>
where
    LE: std::error::Error + Send + Sync + 'static,
{
    fn from(error: PassError) -> Self {
        match error {
            PassError::Calls(e) => Self::CallEdges(e),
            PassError::Imports(e) => Self::ImportEdges(e),
            PassError::Implements(e) => Self::ImplementsEdges(e),
            PassError::ReExports(e) => Self::ReExportEdges(e),
            PassError::Bodies(e) => Self::DeclaredBodyEdges(e),
            PassError::Trace(e) => Self::RequestTrace(e),
        }
    }
}

impl<LE> IngestError<LE>
where
    LE: std::error::Error + Send + Sync + 'static,
{
    /// The missing tool remains structured across host transports.
    pub fn missing_server_executable(&self) -> Option<&crate::MissingServerExecutable> {
        match self {
            Self::CallEdges(CallEdgeError::MissingExecutable(missing))
            | Self::ImportEdges(ImportEdgeError::MissingExecutable(missing))
            | Self::ImplementsEdges(ImplementsEdgeError::MissingExecutable(missing))
            | Self::DeclaredBodyEdges(DeclaredBodyError::MissingExecutable(missing))
            | Self::ReExportEdges(ReExportError::MissingExecutable(missing)) => Some(missing),
            _ => None,
        }
    }

    /// Lifts a worker's [`BageBuildError`] into the pipeline's error type via
    /// the runner's `BageBuildError -> RunFileError` bridge.
    fn from_bage(err: BageBuildError) -> Self {
        IngestError::Build(RunFileError::from(err))
    }
}

/// Where each split unit's name stands now: on the piece whose bytes hold it,
/// the one a server is asked about, or on the head piece when it stands before
/// the unit's bytes (a function bound to a name, `export const f = () => …`),
/// which a server places there. The other pieces name nothing.
fn piece_names(
    names: &HashMap<NodeId, u64>,
    units: &[crate::split::SplitUnit],
    nodes: &[Node],
) -> Vec<(NodeId, u64)> {
    let named: Vec<(u64, &[NodeId])> = units
        .iter()
        .filter_map(|unit| Some((*names.get(&unit.original)?, &unit.pieces[..])))
        .collect();
    if named.is_empty() {
        return Vec::new();
    }
    let pieces: HashSet<&NodeId> = named.iter().flat_map(|(_, pieces)| pieces.iter()).collect();
    let spans: HashMap<&NodeId, (u64, u64)> = nodes
        .iter()
        .filter(|node| pieces.contains(&node.core.id))
        .filter_map(|node| {
            let locator = node.core.locator.as_ref()?;
            Some((&node.core.id, (locator.start_byte, locator.end_byte)))
        })
        .collect();
    named
        .iter()
        .filter_map(|(at, pieces)| {
            let holder = pieces
                .iter()
                .find(|piece| {
                    spans
                        .get(piece)
                        .is_some_and(|(start, end)| (*start..*end).contains(at))
                })
                .or_else(|| {
                    pieces
                        .first()
                        .filter(|head| spans.get(head).is_some_and(|(start, _)| at < start))
                })?;
            Some((holder.clone(), *at))
        })
        .collect()
}

#[cfg(test)]
mod vector_apply_retry_tests;

#[cfg(test)]
mod kept_servers_measure;

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use hylla_blob_fs::FsBlobStore;
    use hylla_doc::PdfiumDocLoader;
    use hylla_llm::{CL100K_BASE, FallbackPolicy, GuardConfig, TokenCounter};
    use hylla_model::{ReleaseStamp, VersionScheme};
    use hylla_storage_sqlite::SqliteStorage;
    use pretty_assertions::assert_eq;
    use tempfile::TempDir;

    use super::*;
    use crate::lsp::peer::{ImportAnswer, Script};
    use crate::testing::{
        LOADING_LIB, calls, implementations, loading_server_candidate, quiescent_signal, refuse,
        resolves, scripted_server, scripted_server_program, shipped_requirements,
    };

    const TEST_EMBEDDING_MODEL: &str = "test/publication-effects-v1";

    /// The reject text names the rule itself and points at no plan label a
    /// reader cannot open.
    #[test]
    fn the_non_committed_meta_text_states_the_rule_alone() {
        let err = IngestError::<std::io::Error>::NonCommittedMeta {
            current: -1,
            scale: Snapshot::SCALE,
        };
        assert_eq!(
            err.to_string(),
            format!(
                "ingest rejected: artifact's recorded latest_version -1 is not committed (not a NON-NEGATIVE integer multiple of {}; a polluted/legacy head)",
                Snapshot::SCALE
            )
        );
    }

    async fn store() -> SqliteStorage {
        let s = SqliteStorage::open_in_memory().await.expect("open");
        s.ensure_schema().await.expect("ensure_schema");
        s
    }

    async fn vector_store(dimension: NonZeroU32) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(dimension)
            .expect("configure embedding dimension before schema");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn blob_store() -> (FsBlobStore, TempDir) {
        let dir = TempDir::new().expect("tempdir");
        let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
        (FsBlobStore::new(root), dir)
    }

    #[test]
    fn operation_identity_binding_is_stable_and_domain_separates_release_intent() {
        let base = hylla_storage::IngestDigest::new("42".repeat(32)).expect("canonical digest");
        let first = bind_operation_identity(base.clone(), Some(b"release-a"));
        assert_eq!(
            first,
            bind_operation_identity(base.clone(), Some(b"release-a")),
            "an exact operation retry must reconstruct the same digest"
        );
        assert_ne!(
            first,
            bind_operation_identity(base.clone(), Some(b"release-b")),
            "a different release identity must not authenticate the checkpoint"
        );
        assert_eq!(
            bind_operation_identity(base.clone(), None),
            base,
            "legacy callers preserve their canonical request digest"
        );
    }

    #[test]
    fn embedding_source_reads_are_repo_anchored_and_cannot_escape() {
        let repo_dir = TempDir::new().expect("repo tempdir");
        let repo = Utf8PathBuf::from_path_buf(repo_dir.path().to_path_buf()).expect("utf8 repo");
        std::fs::create_dir(repo.join("src")).expect("create source dir");
        std::fs::write(repo.join("src/lib.rs"), b"exact bytes").expect("write source");

        assert_eq!(
            read_embedding_source(&repo, Utf8Path::new("src/lib.rs")).expect("relative read"),
            b"exact bytes"
        );
        assert!(
            read_embedding_source(&repo, &repo.join("src/lib.rs")).is_err(),
            "an absolute locator is refused even inside the repo"
        );
        assert!(read_embedding_source(&repo, Utf8Path::new("../escape.rs")).is_err());

        let outside_dir = TempDir::new().expect("outside tempdir");
        let outside =
            Utf8PathBuf::from_path_buf(outside_dir.path().join("escape.rs")).expect("utf8 outside");
        std::fs::write(&outside, b"outside").expect("write outside");
        assert!(read_embedding_source(&repo, &outside).is_err());

        let outside_name = outside_dir
            .path()
            .file_name()
            .expect("outside tempdir basename")
            .to_string_lossy();
        let absolute_parent_escape = repo
            .join("..")
            .join(outside_name.as_ref())
            .join("escape.rs");
        assert!(
            absolute_parent_escape.starts_with(&repo),
            "lexical prefix alone would admit the escape"
        );
        assert!(read_embedding_source(&repo, &absolute_parent_escape).is_err());

        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, repo.join("outside-link"))
                .expect("create outside symlink");
            assert!(read_embedding_source(&repo, Utf8Path::new("outside-link")).is_err());
        }
    }

    #[test]
    fn embedding_logical_run_id_is_injective_and_retry_stable() {
        let left = ArtifactRef::new("a@b", "c:d").expect("left artifact");
        let right = ArtifactRef::new("a", "b@c:d").expect("right artifact");
        assert_eq!(left.to_string(), right.to_string(), "display is ambiguous");

        let version = Snapshot::committed(7).expect("committed snapshot");
        let first = embedding_logical_run_id(&left, version);
        assert_eq!(
            first,
            embedding_logical_run_id(&left, version),
            "same logical ingest retry repeats the run id"
        );
        assert_ne!(
            first,
            embedding_logical_run_id(&right, version),
            "length-prefixed identity separates ambiguous displays"
        );
        assert_ne!(
            first,
            embedding_logical_run_id(&left, Snapshot::committed(8).unwrap()),
            "snapshot is part of the logical operation identity"
        );
    }

    /// A multi-file, multi-language fixture: several bage-routed Rust files
    /// (enough to force genuine worker overlap), a markdown doc, and a JSON
    /// config — every file is `Route::Bage`, so all build on the parallel
    /// path.
    fn fixture_repo() -> TempDir {
        let dir = TempDir::new().expect("tempdir");
        let root = dir.path();
        for i in 0..8 {
            std::fs::write(
                root.join(format!("mod_{i}.rs")),
                format!("fn f{i}() -> i32 {{\n    {i}\n}}\n\nfn g{i}() -> i32 {{\n    {i}\n}}\n"),
            )
            .expect("write rs");
        }
        std::fs::write(
            root.join("README.md"),
            "# Fixture\n\nIntro.\n\n## Usage\n\nUse it.\n",
        )
        .expect("write md");
        std::fs::write(root.join("config.json"), "{\n  \"name\": \"fixture\"\n}\n")
            .expect("write json");
        dir
    }

    fn utf8_root(dir: &TempDir) -> Utf8PathBuf {
        Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 root")
    }

    fn pipeline(
        storage: SqliteStorage,
        blobs: FsBlobStore,
    ) -> IngestPipeline<SqliteStorage, PdfiumDocLoader, FsBlobStore> {
        IngestPipeline::new(storage, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
    }

    /// Pipeline carrying the shared fixture embedding declaration, for the tests
    /// whose subject is downstream of the eligible-content declaration gate.
    fn embedding_pipeline(
        storage: SqliteStorage,
        blobs: FsBlobStore,
    ) -> IngestPipeline<SqliteStorage, PdfiumDocLoader, FsBlobStore> {
        pipeline(storage, blobs)
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
    }

    /// Store matching the shared fixture declaration's width.
    async fn embedding_store() -> SqliteStorage {
        vector_store(crate::testing::dimension()).await
    }

    #[tokio::test]
    async fn applied_checkpoint_retry_finalizes_and_replays_the_exact_report() {
        let repo = TempDir::new().expect("tempdir");
        std::fs::write(repo.path().join("lib.rs"), "fn recover() -> i32 { 1 }\n")
            .expect("write fixture");
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("github.com/me/applied-recovery", "main").unwrap();
        let version = Snapshot::committed(1).unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _blob_dir) = blob_store();
        let pipeline = embedding_pipeline(storage, blobs);
        pipeline.arm_test_stop_after_candidate_apply();

        let stopped = pipeline
            .ingest_with_operation_identity(&root, artifact.clone(), version, b"release-operation")
            .await
            .expect_err("test seam stops after candidate apply");
        assert!(matches!(stopped, IngestError::TestStopAfterCandidateApply));
        assert_eq!(
            observer
                .ingest_checkpoint(&artifact)
                .await
                .expect("checkpoint")
                .expect("applied checkpoint")
                .state,
            IngestCheckpointState::Applied
        );

        let finalized = pipeline
            .ingest_with_operation_identity(&root, artifact.clone(), version, b"release-operation")
            .await
            .expect("retry finalizes applied candidate");
        assert_eq!(
            observer
                .ingest_checkpoint(&artifact)
                .await
                .expect("checkpoint")
                .expect("finalized checkpoint")
                .state,
            IngestCheckpointState::Finalized
        );
        let replay = pipeline
            .ingest_with_operation_identity(&root, artifact, version, b"release-operation")
            .await
            .expect("finalized retry replays");
        assert_eq!(replay, finalized);
    }

    #[tokio::test]
    async fn publication_intent_is_exact_across_candidate_finalize_and_retained_replay() {
        let repo = TempDir::new().expect("tempdir");
        std::fs::write(repo.path().join("lib.rs"), "fn publish() -> i32 { 1 }\n")
            .expect("write fixture");
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("github.com/me/publication-recovery", "main").unwrap();
        let candidate = Snapshot::committed(1).unwrap();
        let mapping = SnapshotVersion {
            snapshot: candidate,
            version: Some(ReleaseStamp {
                scheme: VersionScheme::SemverDecimal,
                value: 42,
            }),
            label: Some("v0.0.42".to_owned()),
            git_hash: Some("0123456789abcdef".to_owned()),
        };
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _blob_dir) = blob_store();
        let pipeline = embedding_pipeline(storage, blobs);
        pipeline.arm_test_stop_after_candidate_apply();

        let stopped = pipeline
            .ingest_with_publication(&root, artifact.clone(), candidate, Some(mapping.clone()))
            .await
            .expect_err("test seam stops after candidate apply");
        assert!(matches!(stopped, IngestError::TestStopAfterCandidateApply));
        let applied = observer
            .ingest_checkpoint(&artifact)
            .await
            .expect("checkpoint read")
            .expect("applied checkpoint");
        assert_eq!(applied.state, IngestCheckpointState::Applied);
        assert_eq!(
            applied.publication_mapping,
            Some(mapping.clone()),
            "candidate retains the exact typed publication intent"
        );

        let finalized = pipeline
            .ingest_with_publication(&root, artifact.clone(), candidate, Some(mapping.clone()))
            .await
            .expect("exact retry finalizes retained candidate");
        let finalized_checkpoint = observer
            .ingest_checkpoint(&artifact)
            .await
            .expect("checkpoint read")
            .expect("finalized checkpoint");
        assert_eq!(
            finalized_checkpoint.publication_mapping, applied.publication_mapping,
            "candidate and finalize carry byte-for-byte equal typed intent"
        );
        assert_eq!(
            observer
                .snapshot_versions(&artifact)
                .await
                .expect("published mapping"),
            vec![mapping.clone()],
            "finalize publishes exactly the retained mapping"
        );

        let replay = pipeline
            .ingest_with_publication(&root, artifact, candidate, Some(mapping))
            .await
            .expect("finalized checkpoint replays");
        assert_eq!(
            replay, finalized,
            "retained replay returns the exact receipt"
        );
    }

    #[tokio::test]
    async fn mismatched_publication_snapshot_has_zero_storage_provider_or_blob_effects() {
        let repo = TempDir::new().expect("tempdir");
        std::fs::write(repo.path().join("lib.rs"), "fn rejected() -> i32 { 1 }\n")
            .expect("write fixture");
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("github.com/me/publication-mismatch", "main").unwrap();
        let candidate = Snapshot::committed(1).unwrap();
        let mapping_snapshot = Snapshot::committed(2).unwrap();
        let mapping = SnapshotVersion {
            snapshot: mapping_snapshot,
            version: Some(ReleaseStamp {
                scheme: VersionScheme::GitOrdinal,
                value: 2,
            }),
            label: None,
            git_hash: Some("fedcba9876543210".to_owned()),
        };
        let dimension = NonZeroU32::new(2).unwrap();
        let storage = vector_store(dimension).await;
        let observer = storage.clone();
        let (embedder, calls) = crate::testing::counting_zero_embedder(TEST_EMBEDDING_MODEL);
        let runtime = ContentEmbeddingRuntime::new(
            embedder,
            GuardConfig {
                max_input_tokens: 8_192,
                margin: 0,
                batch: crate::testing::one_request_limits(),
            },
            TokenCounter::resolve(CL100K_BASE).expect("tokenizer"),
            TEST_EMBEDDING_MODEL,
            dimension,
            FallbackPolicy::Reject,
        )
        .expect("validated runtime");
        let (blobs, blob_dir) = blob_store();
        let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(runtime)
            .with_embedding_units(crate::testing::shipped_embedding_units());

        let error = pipeline
            .ingest_with_publication(&root, artifact.clone(), candidate, Some(mapping))
            .await
            .expect_err("mapping mismatch must fail at the entry boundary");
        assert!(matches!(
            error,
            IngestError::PublicationSnapshotMismatch {
                candidate: actual_candidate,
                mapping_snapshot: actual_mapping,
            } if actual_candidate == candidate.value()
                && actual_mapping == mapping_snapshot.value()
        ));
        assert_eq!(
            calls.load(Ordering::SeqCst),
            0,
            "invalid intent must not contact the provider"
        );
        assert!(
            matches!(
                Storage::get_artifact(&observer, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "invalid intent must not create or advance artifact state"
        );
        assert_eq!(
            observer
                .ingest_checkpoint(&artifact)
                .await
                .expect("checkpoint read"),
            None,
            "invalid intent must not retain candidate state"
        );
        assert!(
            std::fs::read_dir(blob_dir.path())
                .expect("read blob root")
                .next()
                .is_none(),
            "invalid intent must not store blobs"
        );
    }

    #[test]
    fn request_trace_failure_keeps_primary_ingest_error_in_its_source_chain() {
        let primary = IngestError::<std::io::Error>::Cancelled;
        let trace = crate::lsp::trace::TraceError {
            path: "declared-trace.jsonl".into(),
            kind: crate::lsp::trace::TraceFailureKind::Write,
            cause: "disk refused write".to_owned(),
        };
        let error = finish_trace_outcome::<(), _>(Err(primary), Err(trace))
            .expect_err("both failures remain visible");
        let mut cause: Option<&(dyn std::error::Error + 'static)> = Some(&error);
        let mut found = false;
        while let Some(current) = cause {
            found |= current
                .downcast_ref::<IngestError<std::io::Error>>()
                .is_some_and(|error| matches!(error, IngestError::Cancelled));
            found |= current
                .downcast_ref::<Box<IngestError<std::io::Error>>>()
                .is_some_and(|error| matches!(error.as_ref(), IngestError::Cancelled));
            cause = current.source();
        }
        assert!(found, "primary ingest error was hidden: {error}");
        assert!(error.to_string().contains("disk refused write"));
    }

    #[tokio::test]
    async fn existing_request_trace_refuses_before_ingest_publication() {
        let repo = fixture_repo();
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("trace-existing", "main").unwrap();
        let storage = store().await;
        let (blobs, _blob_dir) = blob_store();
        let pipeline = pipeline(storage.clone(), blobs);
        let evidence = tempfile::tempdir().expect("evidence");
        let path = Utf8PathBuf::from_path_buf(evidence.path().join("trace.jsonl")).unwrap();
        std::fs::write(&path, b"retained evidence").expect("existing evidence");
        let declaration = crate::lsp::trace::TraceDeclaration {
            path: path.clone(),
            capacity: std::num::NonZeroUsize::MIN,
        };
        let error = pipeline
            .ingest_with_publication_and_trace(
                &root,
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
                None,
                Some(&declaration),
            )
            .await
            .expect_err("existing destination refuses");
        assert!(matches!(error, IngestError::RequestTrace(ref error) if error.path == path));
        assert_eq!(std::fs::read(&path).unwrap(), b"retained evidence");
        assert!(matches!(
            Storage::get_artifact(&storage, &artifact).await,
            Err(StorageError::ArtifactNotFound(_))
        ));
    }

    #[tokio::test]
    async fn saturated_request_trace_refuses_at_the_pipeline_publication_fence() {
        let repo = fixture_repo();
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("trace-saturated", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _blob_dir) = blob_store();
        let pipeline = embedding_pipeline(storage.clone(), blobs);
        let path = Utf8PathBuf::from("declared-saturated.jsonl");
        let mut trace = crate::lsp::trace::RunTrace::saturated(path.clone());
        let mut lease = None;
        let cancel = CancelToken::new();
        let outcome = pipeline
            .ingest_in_sessions(
                &root,
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
                IngestRunOptions {
                    cancel: &cancel,
                    concurrency: 1,
                    publication_mapping: None,
                    operation_identity: None,
                    request_trace: None,
                },
                &mut lease,
                &mut LeftOut::default(),
                &Timings::default(),
                &mut trace,
            )
            .await;
        if let Some(lease) = lease {
            warn_close_failures(lease.release().await);
        }
        let drained = trace.finish().await;
        let error = outcome.expect_err("lost trace events must prevent publication");
        assert!(
            matches!(&error, IngestError::RequestTrace(error) if error.path == path),
            "{error}"
        );
        // Early phase checks may refuse before the final drain; either path must preserve failure.
        if let Err(error) = drained {
            assert_eq!(error.path, path);
        }
        assert!(matches!(
            Storage::get_artifact(&storage, &artifact).await,
            Err(StorageError::ArtifactNotFound(_))
        ));
        assert!(
            storage
                .ingest_checkpoint(&artifact)
                .await
                .expect("checkpoint")
                .is_none()
        );
    }

    #[tokio::test]
    async fn cancelled_request_trace_drains_without_publication() {
        let repo = fixture_repo();
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("trace-cancelled", "main").unwrap();
        let storage = store().await;
        let (blobs, _blob_dir) = blob_store();
        let pipeline = pipeline(storage.clone(), blobs);
        let evidence = tempfile::tempdir().expect("evidence");
        let path = Utf8PathBuf::from_path_buf(evidence.path().join("trace.jsonl")).unwrap();
        let declaration = crate::lsp::trace::TraceDeclaration {
            path: path.clone(),
            capacity: std::num::NonZeroUsize::MIN,
        };
        let cancel = CancelToken::new();
        cancel.cancel();
        let error = pipeline
            .ingest_inner(
                &root,
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
                IngestRunOptions {
                    cancel: &cancel,
                    concurrency: 1,
                    publication_mapping: None,
                    operation_identity: None,
                    request_trace: Some(&declaration),
                },
            )
            .await
            .expect_err("cancelled ingest refuses");
        assert!(matches!(error, IngestError::Cancelled));
        assert!(
            !path.exists(),
            "pre-cancelled ingest must not create trace evidence"
        );
        assert!(matches!(
            Storage::get_artifact(&storage, &artifact).await,
            Err(StorageError::ArtifactNotFound(_))
        ));
    }

    /// Parallel assembly must preserve the serial result and walk order.
    #[tokio::test]
    async fn parallel_run_report_is_identical_to_serial_baseline() {
        let repo = fixture_repo();
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("github.com/me/par", "main").unwrap();
        let cancel = CancelToken::new();

        let (b1, _d1) = blob_store();
        let serial = embedding_pipeline(embedding_store().await, b1);
        let serial_report = serial
            .ingest_inner(
                &root,
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
                IngestRunOptions {
                    cancel: &cancel,
                    concurrency: 1,
                    publication_mapping: None,
                    operation_identity: None,
                    request_trace: None,
                },
            )
            .await
            .expect("serial ingest");

        let (b8, _d8) = blob_store();
        let parallel = embedding_pipeline(embedding_store().await, b8);
        let parallel_report = parallel
            .ingest_inner(
                &root,
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
                IngestRunOptions {
                    cancel: &cancel,
                    concurrency: 8,
                    publication_mapping: None,
                    operation_identity: None,
                    request_trace: None,
                },
            )
            .await
            .expect("parallel ingest");

        assert!(
            parallel_report.files_ingested >= 10,
            "sanity: multi-file fixture"
        );
        assert_eq!(
            serial_report, parallel_report,
            "parallel report must equal the serial baseline exactly"
        );
    }

    /// A pre-cancelled token short-circuits before [`Storage::apply`]: the run
    /// returns [`IngestError::Cancelled`] and leaves NO trace in storage (the
    /// artifact is never recorded).
    #[tokio::test]
    async fn cancelled_ingest_is_a_pure_no_op_against_storage() {
        let repo = fixture_repo();
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("github.com/me/cancelled", "main").unwrap();

        let storage = store().await;
        let (blobs, _bd) = blob_store();
        let cancel = CancelToken::new();
        cancel.cancel();

        let p = pipeline(storage, blobs);
        let err = p
            .ingest_with_cancel(
                &root,
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
                &cancel,
            )
            .await
            .expect_err("a pre-cancelled ingest must not succeed");
        assert!(matches!(err, IngestError::Cancelled), "got {err:?}");

        // Nothing was written: the artifact was never recorded. Go through the
        // `Storage` trait (not `SqliteStorage`'s inherent method) so the error
        // is the port's `StorageError`.
        let read = Storage::get_artifact(p.storage.as_ref(), &artifact).await;
        assert!(
            matches!(read, Err(StorageError::ArtifactNotFound(_))),
            "cancelled ingest must leave storage untouched, got {read:?}"
        );
    }

    /// A dirty git work tree (untracked file present) is REJECTED with
    /// [`IngestError::DirtyTree`] BEFORE any write — the artifact is never
    /// recorded (no apply, so structurally no mapping row a CLI caller would
    /// record afterwards). Without the guard a dirty tree would ingest and
    /// record a provenance-lying HEAD-hash mapping.
    #[tokio::test]
    async fn dirty_git_tree_is_rejected_before_any_write() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        gix::init(root.as_std_path()).expect("gix init");
        // An untracked source file makes the tree dirty AND gives the walk a
        // real file to (not) ingest.
        std::fs::write(
            root.join("lib.rs").as_std_path(),
            "fn f() -> i32 {\n    1\n}\n",
        )
        .expect("write untracked file");

        let artifact = ArtifactRef::new("github.com/me/dirty", "main").unwrap();
        let storage = store().await;
        let (blobs, _bd) = blob_store();
        let p = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages());

        let err = p
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("dirty tree must be rejected by default");
        match &err {
            IngestError::DirtyTree { paths, .. } => assert_eq!(paths, &vec!["lib.rs".to_owned()]),
            other => panic!("expected DirtyTree, got {other:?}"),
        }
        assert!(err.to_string().contains("lib.rs"), "{err}");

        // Pure no-op: nothing was applied, so the artifact was never recorded.
        let read = Storage::get_artifact(&storage, &artifact).await;
        assert!(
            matches!(read, Err(StorageError::ArtifactNotFound(_))),
            "rejected dirty ingest must write nothing, got {read:?}"
        );
    }

    /// A detached HEAD is on no branch, so no artifact's branch can match it; the
    /// refusal names the commit and writes nothing.
    #[tokio::test]
    async fn detached_head_is_refused_naming_it_before_any_write() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        let repo = gix::init(root.as_std_path()).expect("gix init");
        let tree = repo
            .write_object(gix::objs::Tree::empty())
            .expect("write empty tree")
            .detach();
        let sig = gix::actor::SignatureRef {
            name: "T".into(),
            email: "t@t.test".into(),
            time: "1700000000 +0000",
        };
        let commit = repo
            .commit_as(sig, sig, "HEAD", "c1", tree, None::<gix::ObjectId>)
            .expect("commit")
            .detach();
        std::fs::write(root.join(".git/HEAD").as_std_path(), format!("{commit}\n"))
            .expect("detach HEAD");

        let artifact = ArtifactRef::new("github.com/me/detached", "main").unwrap();
        let storage = store().await;
        let (blobs, _bd) = blob_store();
        let p = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages());

        let err = p
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("detached HEAD must be refused");
        match &err {
            IngestError::BranchNotCheckedOut {
                declared,
                checked_out: crate::git::CheckedOut::Detached { commit: named },
                ..
            } => {
                assert_eq!(declared, "main");
                assert_eq!(named, &commit.to_string());
            }
            other => panic!("expected BranchNotCheckedOut(Detached), got {other:?}"),
        }
        let text = err.to_string();
        assert!(
            text.contains("detached HEAD") && text.contains(&commit.to_string()),
            "refusal must name the detached HEAD: {text}"
        );
        let read = Storage::get_artifact(&storage, &artifact).await;
        assert!(
            matches!(read, Err(StorageError::ArtifactNotFound(_))),
            "refused ingest must write nothing, got {read:?}"
        );
    }

    /// A clean git work tree on `main` whose head commits `files` flat at the
    /// root, every file checked out and indexed. Returns the head commit.
    fn commit_main(root: &Utf8Path, files: &[(&str, &str)]) -> gix::ObjectId {
        let repo = gix::init(root.as_std_path()).expect("gix init");
        std::fs::write(
            root.join(".git/HEAD").as_std_path(),
            "ref: refs/heads/main\n",
        )
        .expect("HEAD on main");
        let mut tree = gix::objs::Tree::empty();
        for (name, body) in files {
            tree.entries.push(gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Blob.into(),
                filename: (*name).into(),
                oid: repo.write_blob(body.as_bytes()).expect("blob").detach(),
            });
            std::fs::write(root.join(name).as_std_path(), body).expect("checkout");
        }
        tree.entries.sort();
        let tree = repo.write_object(&tree).expect("tree").detach();
        let sig = gix::actor::SignatureRef {
            name: "T".into(),
            email: "t@t.test".into(),
            time: "1700000000 +0000",
        };
        let head = repo
            .commit_as(sig, sig, "HEAD", "c1", tree, None::<gix::ObjectId>)
            .expect("commit")
            .detach();
        index_main_head(root);
        head
    }

    /// A checkout that differs from its branch is refused before any write,
    /// naming each dirty file: an untracked file and an edited tracked file
    /// alike. Nothing can let it through, since the graph would carry a commit
    /// the tree does not match.
    #[tokio::test]
    async fn a_dirty_checkout_is_refused_naming_its_files_before_any_write() {
        let cases: [(&str, &str, &str); 2] = [
            (
                "untracked file",
                "extra.rs",
                "fn untracked_only() -> i32 {\n    2\n}\n",
            ),
            (
                "edited tracked file",
                "lib.rs",
                "fn tracked() -> i32 {\n    1\n}\n\nfn worktree_only() {}\n",
            ),
        ];
        for (case, path, body) in cases {
            let dir = TempDir::new().expect("tempdir");
            let root = utf8_root(&dir);
            commit_main(&root, &[("lib.rs", "fn tracked() -> i32 {\n    1\n}\n")]);
            std::fs::write(root.join(path).as_std_path(), body).expect("dirty the checkout");

            let artifact = ArtifactRef::new("github.com/me/dirty", "main").unwrap();
            let storage = store().await;
            let (blobs, _bd) = blob_store();
            let p = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
                .with_language_servers(crate::testing::serverless_languages());

            let err = p
                .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
                .await
                .expect_err(case);
            match &err {
                IngestError::DirtyTree { paths, .. } => {
                    assert_eq!(paths, &vec![path.to_owned()], "{case}");
                }
                other => panic!("{case}: expected DirtyTree, got {other:?}"),
            }
            assert!(err.to_string().contains(path), "{case}: {err}");
            let read = Storage::get_artifact(&storage, &artifact).await;
            assert!(
                matches!(read, Err(StorageError::ArtifactNotFound(_))),
                "{case}: a refused ingest must write nothing, got {read:?}"
            );
        }
    }

    /// The tree must be clean except for files the ingest itself leaves out:
    /// a path the branch's committed `.hylla/ingest-ignore` or the call's ignore list
    /// excludes never reaches the graph, so it never refuses the ingest. A
    /// dirty path the ingest would read still refuses, named.
    #[tokio::test]
    async fn a_dirty_path_the_ingest_ignores_does_not_refuse_it() {
        type Case = (
            &'static str,
            &'static [&'static str],
            &'static [(&'static str, &'static str)],
            Option<&'static [&'static str]>,
        );
        let cases: [Case; 6] = [
            (
                "untracked, left out by the committed .ignore",
                &[],
                &[("scratch.log", "x\n")],
                None,
            ),
            (
                "untracked folder, left out by the committed .ignore",
                &[],
                &[("build/out.rs", "fn out() {}\n")],
                None,
            ),
            (
                "untracked, left out by --ignore",
                &["*.tmp"],
                &[("notes.tmp", "x\n")],
                None,
            ),
            (
                "untracked, left out by neither",
                &["*.tmp"],
                &[("notes.tmp", "x\n"), ("extra.rs", "fn extra() {}\n")],
                Some(&["extra.rs"]),
            ),
            (
                "untracked folder, only partly left out",
                &["*.tmp"],
                &[("drafts/a.tmp", "x\n"), ("drafts/b.rs", "fn b() {}\n")],
                Some(&["drafts"]),
            ),
            (
                "edited file the ingest reads",
                &["*.tmp"],
                &[("lib.rs", "fn kept() -> i32 {\n    2\n}\n")],
                Some(&["lib.rs"]),
            ),
        ];
        for (case, call_ignore, dirty, refused) in cases {
            let dir = TempDir::new().expect("tempdir");
            let root = utf8_root(&dir);
            commit_files(
                &root,
                &[
                    ("lib.rs", "fn kept() -> i32 {\n    1\n}\n"),
                    (".hylla/ingest-ignore", "*.log\nbuild/\n"),
                ],
            );
            for (path, body) in dirty {
                let full = root.join(path);
                std::fs::create_dir_all(full.parent().expect("parent")).expect("dirs");
                std::fs::write(full.as_std_path(), body).expect("dirty the checkout");
            }
            let artifact = ArtifactRef::new("github.com/me/ignored-dirt", "main").unwrap();
            let storage = embedding_store().await;
            let (blobs, _bd) = blob_store();
            let p = embedding_pipeline(storage.clone(), blobs)
                .with_call_ignore(CallIgnore::new(call_ignore).expect("pattern"));

            let result = p
                .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
                .await;
            match (refused, &result) {
                (None, Ok(_)) => {}
                (Some(named), Err(IngestError::DirtyTree { paths, .. })) => {
                    assert_eq!(paths.as_slice(), named, "{case}");
                    let read = Storage::get_artifact(&storage, &artifact).await;
                    assert!(
                        matches!(read, Err(StorageError::ArtifactNotFound(_))),
                        "{case}: a refused ingest must write nothing, got {read:?}"
                    );
                }
                (_, other) => panic!("{case}: expected refusal {refused:?}, got {other:?}"),
            }
        }
    }

    /// A staged rename counts both its sides: a file the ingest reads, moved
    /// to a name the committed `.hylla/ingest-ignore` leaves out, still leaves the tree
    /// without the file the branch holds, so the ingest refuses and names it.
    #[tokio::test]
    async fn a_staged_rename_to_an_ignored_name_refuses_naming_its_source() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        let body = "fn kept() -> i32 {\n    1\n}\n";
        let rules = "*.log\n";
        let (hylla_dir, ignore_name) = crate::committed_ignore::IGNORE_FILE
            .split_once('/')
            .expect("the ignore file sits in a folder");
        commit_files(
            &root,
            &[
                ("lib.rs", body),
                (crate::committed_ignore::IGNORE_FILE, rules),
            ],
        );
        let repo = gix::open(root.as_std_path()).expect("open repo");
        let mut hylla = gix::objs::Tree::empty();
        hylla.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Blob.into(),
            filename: ignore_name.into(),
            oid: repo.write_blob(rules.as_bytes()).expect("blob").detach(),
        });
        let hylla = repo.write_object(&hylla).expect("tree").detach();
        let mut staged = gix::objs::Tree::empty();
        staged.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Blob.into(),
            filename: "scratch.log".into(),
            oid: repo.write_blob(body.as_bytes()).expect("blob").detach(),
        });
        staged.entries.push(gix::objs::tree::Entry {
            mode: gix::objs::tree::EntryKind::Tree.into(),
            filename: hylla_dir.into(),
            oid: hylla,
        });
        staged.entries.sort();
        let staged = repo.write_object(&staged).expect("tree").detach();
        repo.index_from_tree(staged.as_ref())
            .expect("index from tree")
            .write(gix::index::write::Options::default(), Default::default())
            .expect("write index");
        std::fs::rename(
            root.join("lib.rs").as_std_path(),
            root.join("scratch.log").as_std_path(),
        )
        .expect("git mv lib.rs scratch.log");

        let artifact = ArtifactRef::new("github.com/me/renamed", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let p = embedding_pipeline(storage.clone(), blobs);
        let err = p
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("a staged rename of a read file must refuse");
        match &err {
            IngestError::DirtyTree { paths, .. } => {
                assert_eq!(paths, &vec!["lib.rs".to_owned()]);
            }
            other => panic!("expected DirtyTree, got {other:?}"),
        }
        let read = Storage::get_artifact(&storage, &artifact).await;
        assert!(
            matches!(read, Err(StorageError::ArtifactNotFound(_))),
            "a refused ingest must write nothing, got {read:?}"
        );
    }

    /// A file the branch's committed `.hylla/ingest-ignore` comes to leave out
    /// is closed by the next ingest, as a deleted file is: the graph never
    /// keeps serving a file its declaration has dropped.
    #[tokio::test]
    async fn a_file_a_committed_ignore_drops_is_closed_by_the_next_ingest() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        commit_main(
            &root,
            &[
                ("lib.rs", "fn kept() -> i32 {\n    1\n}\n"),
                ("dropped.rs", "fn dropped() -> i32 {\n    2\n}\n"),
            ],
        );
        let artifact = ArtifactRef::new("github.com/me/ignore-evicts", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let p = embedding_pipeline(storage.clone(), blobs);
        let open_files = |rows: Vec<Node>| -> BTreeSet<String> {
            rows.iter()
                .filter_map(|n| n.core.locator.as_ref())
                .map(|l| l.file_path.to_string())
                .collect()
        };

        p.ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("first ingest");
        assert_eq!(
            open_files(node_rows(&storage, &scope, None).await),
            BTreeSet::from(["dropped.rs".to_owned(), "lib.rs".to_owned()]),
            "precondition: both files are in the graph"
        );

        commit_files(
            &root,
            &[
                ("lib.rs", "fn kept() -> i32 {\n    1\n}\n"),
                ("dropped.rs", "fn dropped() -> i32 {\n    2\n}\n"),
                (".hylla/ingest-ignore", "dropped.rs\n"),
            ],
        );
        let report = p
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("second ingest");
        assert_eq!(report.files_walked, 1, "{report:?}");
        assert_eq!(
            open_files(node_rows(&storage, &scope, None).await),
            BTreeSet::from(["lib.rs".to_owned()]),
            "a file the committed `.hylla/ingest-ignore` drops must not stay open"
        );
        let closed: Vec<Node> = all_committed_rows(&storage, &scope)
            .await
            .into_iter()
            .filter(|n| {
                n.core
                    .locator
                    .as_ref()
                    .is_some_and(|l| l.file_path == "dropped.rs")
            })
            .collect();
        assert!(
            !closed.is_empty() && closed.iter().all(|n| n.version.snapshot_end.is_some()),
            "its rows stay as history, every window closed: {closed:?}"
        );
    }

    /// The path of every open file root in `rows`: a row whose id is the path
    /// id of its name, which is how the store's eviction reaches it.
    fn open_file_roots(artifact: &ArtifactRef, rows: &[Node]) -> BTreeSet<String> {
        rows.iter()
            .filter(|n| n.version.snapshot_end.is_none())
            .filter(|n| n.core.id == crate::builder::code::file_node_id(artifact, &n.core.name))
            .map(|n| n.core.name.to_string())
            .collect()
    }

    /// A file deleted from the branch closes with the next ingest, located
    /// rows and file root alike. An empty Markdown file, whose only row is its
    /// locator-less `doc.File` root, closes too: no located row names it.
    #[tokio::test]
    async fn a_file_deleted_from_the_branch_is_closed_by_the_next_ingest() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        commit_main(
            &root,
            &[
                ("lib.rs", "fn kept() -> i32 {\n    1\n}\n"),
                ("gone.rs", "fn gone() -> i32 {\n    2\n}\n"),
                ("empty.md", ""),
            ],
        );
        let artifact = ArtifactRef::new("github.com/me/delete-evicts", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let p = embedding_pipeline(storage.clone(), blobs);
        p.ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("first");
        let first = node_rows(&storage, &scope, None).await;
        assert_eq!(
            open_file_roots(&artifact, &first),
            BTreeSet::from([
                "empty.md".to_owned(),
                "gone.rs".to_owned(),
                "lib.rs".to_owned()
            ]),
            "precondition: every file has an open root"
        );
        assert!(
            !first.iter().any(|n| n
                .core
                .locator
                .as_ref()
                .is_some_and(|l| l.file_path == "empty.md")),
            "precondition: the empty file has no located row, only its root"
        );

        commit_removing(&root, &["gone.rs", "empty.md"]);
        p.ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("second");
        let open = node_rows(&storage, &scope, None).await;
        assert_eq!(
            open_file_roots(&artifact, &open),
            BTreeSet::from(["lib.rs".to_owned()]),
            "no deleted file keeps an open root"
        );
        let located: BTreeSet<String> = open
            .iter()
            .filter_map(|n| n.core.locator.as_ref())
            .map(|l| l.file_path.to_string())
            .collect();
        assert_eq!(located, BTreeSet::from(["lib.rs".to_owned()]));
    }

    /// A directory may be one of several subtrees sharing an artifact, so a
    /// directory ingest closes only what it walked: ingesting a second subtree
    /// into the artifact leaves the first one's rows open.
    #[tokio::test]
    async fn a_directory_ingest_leaves_another_subtree_of_its_artifact_open() {
        let alpha = TempDir::new().expect("alpha");
        let beta = TempDir::new().expect("beta");
        std::fs::write(alpha.path().join("a.rs"), "fn a() -> i32 {\n    1\n}\n").unwrap();
        std::fs::write(beta.path().join("b.rs"), "fn b() -> i32 {\n    2\n}\n").unwrap();
        let artifact = ArtifactRef::new("github.com/me/two-subtrees", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let p = embedding_pipeline(storage.clone(), blobs);
        p.ingest(
            &utf8_root(&alpha),
            artifact.clone(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("alpha");
        p.ingest(
            &utf8_root(&beta),
            artifact.clone(),
            Snapshot::committed(2).unwrap(),
        )
        .await
        .expect("beta");
        assert_eq!(
            open_file_roots(&artifact, &node_rows(&storage, &scope, None).await),
            BTreeSet::from(["a.rs".to_owned(), "b.rs".to_owned()]),
            "the subtree the second ingest never walked stays open"
        );
    }

    /// A commit whose only change is a committed `.hylla/ingest-ignore`
    /// dropping a file writes no row: nothing else changed, so every other row
    /// is kept. The ingest must still close the dropped file at its own snapshot rather
    /// than refuse an eviction that carries no row to date it.
    #[tokio::test]
    async fn an_ingest_whose_only_change_drops_a_file_still_closes_it() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        commit_main(
            &root,
            &[
                ("lib.rs", "fn kept() -> i32 {\n    1\n}\n"),
                ("notes.md", "# Notes\n\nKept out later.\n"),
            ],
        );
        let artifact = ArtifactRef::new("github.com/me/evict-only", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let p = embedding_pipeline(storage.clone(), blobs);
        p.ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("first");
        assert!(
            open_file_roots(&artifact, &node_rows(&storage, &scope, None).await)
                .contains("notes.md"),
            "precondition: the markdown file is in the graph"
        );

        commit_files(
            &root,
            &[
                ("lib.rs", "fn kept() -> i32 {\n    1\n}\n"),
                ("notes.md", "# Notes\n\nKept out later.\n"),
                (".hylla/ingest-ignore", "notes.md\n"),
            ],
        );
        let report = p
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("an ingest that only drops a file publishes");
        let open = node_rows(&storage, &scope, None).await;
        assert!(
            open.iter()
                .all(|n| n.version.snapshot_start == Snapshot::committed(1).unwrap()),
            "precondition: no row was rewritten, so the batch dated nothing: {report:?}"
        );
        assert!(
            !open_file_roots(&artifact, &open).contains("notes.md"),
            "the dropped file's root is closed"
        );
        assert!(
            !open.iter().any(|n| n
                .core
                .locator
                .as_ref()
                .is_some_and(|l| l.file_path == "notes.md")),
            "and every located row of it"
        );
    }

    fn commit_mapping(snapshot: Snapshot, hash: &str) -> SnapshotVersion {
        SnapshotVersion {
            snapshot,
            version: Some(ReleaseStamp::git_ordinal(1)),
            label: None,
            git_hash: Some(hash.to_owned()),
        }
    }

    /// Everything a second ingest could have touched, read back from the store.
    async fn published_state(
        storage: &SqliteStorage,
        artifact: &ArtifactRef,
    ) -> (
        Snapshot,
        u64,
        Vec<SnapshotVersion>,
        Option<IngestCheckpoint>,
        u64,
    ) {
        (
            Storage::get_artifact(storage, artifact)
                .await
                .expect("artifact")
                .latest_version,
            storage
                .artifact_mutation_epoch(artifact)
                .await
                .expect("epoch"),
            Storage::snapshot_versions(storage, artifact)
                .await
                .expect("mappings"),
            storage
                .ingest_checkpoint(artifact)
                .await
                .expect("checkpoint"),
            Storage::graph_head(storage, Some(Scope::Artifact(artifact.clone())))
                .await
                .expect("head")
                .node_count,
        )
    }

    /// Writes an index matching `main`'s head tree, so the work tree reads
    /// as clean to ingest's dirty check.
    fn index_main_head(root: &Utf8Path) {
        let repo = gix::open(root.as_std_path()).expect("open repo");
        let tree = repo
            .head_commit()
            .expect("head commit")
            .tree_id()
            .expect("head tree")
            .detach();
        repo.index_from_tree(tree.as_ref())
            .expect("index from tree")
            .write(gix::index::write::Options::default(), Default::default())
            .expect("write index");
    }

    /// An amended tip has dropped an ingested commit from the branch's
    /// first-parent line: the ingest refuses before any write and names it.
    #[tokio::test]
    async fn an_amended_tip_refuses_before_any_write_naming_the_lost_commit() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        let c1 = commit_main(&root, &[("lib.rs", "fn f() -> i32 {\n    1\n}\n")]);
        commit_next(&root, &[("lib.rs", "fn f() -> i32 {\n    2\n}\n")]);
        let repo = gix::open(root.as_std_path()).expect("open repo");
        let c2 = repo.head_id().expect("head").detach().to_string();
        let artifact = ArtifactRef::new("github.com/me/amended", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let p = embedding_pipeline(storage.clone(), blobs);
        let one = Snapshot::committed(1).unwrap();
        let two = Snapshot::committed(2).unwrap();
        p.ingest_with_publication(&root, artifact.clone(), one, Some(commit_mapping(one, &c2)))
            .await
            .expect("the first ingest publishes the commit");
        let before = published_state(&storage, &artifact).await;

        let body = "fn f() -> i32 {\n    3\n}\n";
        let blob = repo.write_blob(body.as_bytes()).expect("blob").detach();
        let tree = gix::objs::Tree {
            entries: vec![gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Blob.into(),
                filename: "lib.rs".into(),
                oid: blob,
            }],
        };
        let tree = repo.write_object(&tree).expect("tree").detach();
        let who = gix::actor::Signature {
            name: "T".into(),
            email: "t@t.test".into(),
            time: gix::date::Time {
                seconds: 1_700_000_002,
                offset: 0,
            },
        };
        let amended = repo
            .write_object(&gix::objs::Commit {
                message: "amended".into(),
                tree,
                author: who.clone(),
                committer: who,
                encoding: None,
                parents: [c1].into_iter().collect(),
                extra_headers: Vec::new(),
            })
            .expect("amend")
            .detach();
        repo.reference(
            "refs/heads/main",
            amended,
            gix::refs::transaction::PreviousValue::Any,
            "amend",
        )
        .expect("main at the amended commit");
        let amended = amended.to_string();
        std::fs::write(root.join("lib.rs").as_std_path(), body).expect("checkout");
        index_main_head(&root);

        let err = p
            .ingest_with_publication(
                &root,
                artifact.clone(),
                two,
                Some(commit_mapping(two, &amended)),
            )
            .await
            .expect_err("a rewritten branch must refuse");
        match &err {
            IngestError::HistoryRewritten { tip, lost, .. } => {
                assert_eq!(tip, &amended);
                assert_eq!(lost, &vec![c2.clone()]);
            }
            other => panic!("expected HistoryRewritten, got {other:?}"),
        }
        let message = err.to_string();
        assert!(message.contains(&c2), "names the lost commit: {message}");
        assert!(
            message.contains("Nothing was written")
                && message.contains("check it out on a branch of its own")
                && message.contains("--artifact-id github.com/me/amended`")
                && !message.contains("--branch"),
            "says the corpus is untouched and how to ingest it apart: {message}"
        );
        assert_eq!(
            published_state(&storage, &artifact).await,
            before,
            "the refused ingest wrote nothing"
        );
    }

    /// Re-ingesting the commit an earlier snapshot already published refuses
    /// before any write. Finalize alone would reject the duplicate hash only
    /// after the candidate rows had landed, leaving an `Applied` checkpoint that
    /// blocks every later ingest.
    #[tokio::test]
    async fn reingesting_an_already_published_commit_refuses_before_any_write() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        let head = commit_main(&root, &[("lib.rs", "fn f() -> i32 {\n    1\n}\n")]);
        let head = head.to_string();
        let artifact = ArtifactRef::new("github.com/me/same-commit", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let p = embedding_pipeline(storage.clone(), blobs);
        let one = Snapshot::committed(1).unwrap();
        let two = Snapshot::committed(2).unwrap();

        p.ingest_with_publication(
            &root,
            artifact.clone(),
            one,
            Some(commit_mapping(one, &head)),
        )
        .await
        .expect("first ingest publishes the commit");
        let before = published_state(&storage, &artifact).await;

        let err = p
            .ingest_with_publication(
                &root,
                artifact.clone(),
                two,
                Some(commit_mapping(two, &head)),
            )
            .await
            .expect_err("the same commit must refuse");
        match &err {
            IngestError::CommitAlreadyIngested {
                git_hash,
                existing_snapshot,
            } => {
                assert_eq!(git_hash, &head);
                assert_eq!(*existing_snapshot, one.value());
            }
            other => panic!("expected CommitAlreadyIngested, got {other:?}"),
        }
        assert!(
            err.to_string().contains("Nothing was written"),
            "the refusal says the corpus is untouched: {err}"
        );
        assert_eq!(
            published_state(&storage, &artifact).await,
            before,
            "head, epoch, mappings, checkpoint and nodes are exactly as before"
        );

        // Control: a commit no snapshot holds publishes, so the refusal is
        // keyed on the hash and not on "any second ingest".
        p.ingest_with_publication(
            &root,
            artifact.clone(),
            two,
            Some(commit_mapping(
                two,
                "ffffffffffffffffffffffffffffffffffffffff",
            )),
        )
        .await
        .expect("a new commit publishes");
        assert_eq!(
            Storage::get_artifact(&storage, &artifact)
                .await
                .unwrap()
                .latest_version,
            two
        );
    }

    /// A re-ingest REFUSES while working rows exist, and the rows SURVIVE.
    ///
    /// The band carries no liveness predicate, so "stranded" is unprovable from
    /// here and a sweep cannot tell a crashed session from an agent mid-edit.
    /// Refusing both is the only choice that cannot destroy live work; the
    /// genuinely abandoned band is recovered by an explicit GDD abandon.
    #[tokio::test]
    async fn reingest_refuses_while_working_band_rows_exist() {
        use futures::StreamExt;

        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        // Non-git tempdir: no dirtiness notion, so the dirty-gate admits it.
        std::fs::write(
            root.join("lib.rs").as_std_path(),
            "fn f() -> i32 {\n    1\n}\n",
        )
        .expect("write file");

        let artifact = ArtifactRef::new("github.com/me/reconcile", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let p = embedding_pipeline(storage.clone(), blobs);

        // Clean first ingest at committed band 1.
        let first = p
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("first ingest");
        assert!(first.reconcile.is_clean(), "nothing to reconcile yet");

        // An open edit session: a real located HEAD node advanced once
        // (committed(1) -> working(1,1)) with no promote/abandon.
        let head_nodes: Vec<Node> = SqliteStorage::nodes(
            &storage,
            hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
        )
        .map(|r| r.expect("stream node"))
        .collect()
        .await;
        let target = head_nodes
            .into_iter()
            .find(|n| n.core.locator.is_some())
            .expect("a located node to edit");
        let region = target.core.locator.as_ref().unwrap().region_hash.clone();
        storage
            .advance_working(hylla_storage::WorkingAdvance {
                node: target.clone(),
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: region,
            })
            .await
            .expect("stranded first edit");

        let working = Snapshot::working(1, 1).expect("working snapshot");
        assert_eq!(
            stranded_working_rows(&storage, &scope, working).await,
            1,
            "the edit session exists before the re-ingest"
        );

        // The re-ingest a user runs without realising the session is open.
        let err = p
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect_err("an open edit session must REFUSE the re-ingest");
        match &err {
            IngestError::EditSessionOpen(EditSessionOpen {
                artifact: refused,
                band,
                row_count,
            }) => {
                assert_eq!(refused, &artifact);
                assert_eq!(*band, 1);
                // A first edit opens the working row AND closes the committed
                // original into the band; both carry a working stamp.
                assert_eq!(*row_count, 2, "the open edit plus its closed original");
            }
            other => panic!("expected EditSessionOpen, got {other:?}"),
        }

        // Read rows, not a report: the session is untouched.
        assert_eq!(
            stranded_working_rows(&storage, &scope, working).await,
            1,
            "the refused ingest must leave the edit session intact"
        );
        assert_eq!(
            Storage::get_artifact(&storage, &artifact)
                .await
                .expect("meta present")
                .latest_version,
            Snapshot::committed(1).unwrap(),
            "a refused ingest advances nothing"
        );
    }

    /// An edit that lands AFTER the up-front working-band check must still
    /// refuse the ingest, and its rows must survive: the check before the walk
    /// holds no lock, so only the candidate-apply transaction can see a
    /// session that opened while the ingest was walking and building.
    async fn edit_landing_mid_ingest_refuses_and_survives(at: TestInjectAt) {
        use futures::StreamExt;

        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        std::fs::write(
            root.join("lib.rs").as_std_path(),
            "fn f() -> i32 {\n    1\n}\n",
        )
        .expect("write file");

        let artifact = ArtifactRef::new("github.com/me/mid-ingest-edit", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let p = embedding_pipeline(storage.clone(), blobs);
        let one = Snapshot::committed(1).unwrap();
        p.ingest(&root, artifact.clone(), one)
            .await
            .expect("first ingest");

        let target = SqliteStorage::nodes(
            &storage,
            hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
        )
        .map(|r| r.expect("stream node"))
        .collect::<Vec<Node>>()
        .await
        .into_iter()
        .find(|n| n.core.locator.is_some())
        .expect("a located node to edit");
        let region = target.core.locator.as_ref().unwrap().region_hash.clone();

        // The agent's edit, landing while the second ingest is in flight.
        let editor = storage.clone();
        p.arm_test_injection(
            at,
            Box::new(move || {
                Box::pin(async move {
                    editor
                        .advance_working(hylla_storage::WorkingAdvance {
                            node: target,
                            expected_snapshot: one,
                            expected_region_hash: region,
                        })
                        .await
                        .expect("the mid-ingest edit lands");
                })
            }),
        );

        let err = p
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect_err("an edit landing mid-ingest must refuse the ingest");
        assert!(p.test_injection_fired(), "the edit was injected");
        match &err {
            IngestError::EditSessionOpen(EditSessionOpen {
                artifact: refused,
                band,
                row_count,
            }) => {
                assert_eq!(refused, &artifact);
                assert_eq!(*band, 1);
                assert_eq!(*row_count, 2, "the open edit plus its closed original");
            }
            other => panic!("expected EditSessionOpen, got {other:?}"),
        }

        // Read rows, not the error: the edit survives and nothing published.
        let working = Snapshot::working(1, 1).expect("working snapshot");
        assert_eq!(
            stranded_working_rows(&storage, &scope, working).await,
            1,
            "the mid-ingest edit must survive the refused ingest"
        );
        assert_eq!(
            Storage::get_artifact(&storage, &artifact)
                .await
                .expect("meta present")
                .latest_version,
            one,
            "a refused ingest publishes nothing"
        );
        let checkpoint = Storage::ingest_checkpoint(&storage, &artifact)
            .await
            .expect("checkpoint read")
            .expect("the first ingest's checkpoint");
        assert_eq!(
            checkpoint.candidate_snapshot, one,
            "no second candidate was applied"
        );
    }

    #[tokio::test]
    async fn edit_landing_after_the_working_band_check_refuses_and_survives() {
        edit_landing_mid_ingest_refuses_and_survives(TestInjectAt::AfterWorkingBandCheck).await;
    }

    #[tokio::test]
    async fn edit_landing_just_before_candidate_apply_refuses_and_survives() {
        edit_landing_mid_ingest_refuses_and_survives(TestInjectAt::BeforeCandidateApply).await;
    }

    /// Build-surface re-ingest idempotency: a repo carrying a `Cargo.lock` + a CI workflow
    /// ingested TWICE (committed band 1 then 2) must NOT raise `DuplicateNodeId`
    /// on the surface/deps nodes — their ids are stable per (artifact, path), so
    /// the second apply UPSERTS them, closing the band-1 windows forward-only
    /// (windows_closed > 0) rather than colliding. Locks the surface-node churn
    /// path the pipeline wiring introduced.
    #[tokio::test]
    async fn reingest_of_surface_nodes_churns_windows_forward_without_duplicate_id() {
        let dir = TempDir::new().expect("tempdir");
        let p = dir.path();
        std::fs::write(
            p.join("Cargo.lock"),
            "[[package]]\nname = \"root\"\nversion = \"1.0.0\"\ndependencies = [\"a\"]\n\n[[package]]\nname = \"a\"\nversion = \"1.0.0\"\n",
        )
        .expect("Cargo.lock");
        std::fs::create_dir_all(p.join(".github/workflows")).expect("mkdir workflows");
        std::fs::write(p.join(".github/workflows/ci.yml"), "name: ci\n").expect("ci.yml");
        std::fs::write(p.join("Dockerfile"), "FROM scratch\n").expect("Dockerfile");
        std::fs::write(p.join("lib.rs"), "pub fn f() -> i32 {\n    1\n}\n").expect("lib.rs");
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/reingest-surfaces", "main").unwrap();

        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let pl = embedding_pipeline(storage, blobs);

        let first = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("first ingest");
        // The lockfile graph + surface nodes landed on the first pass.
        assert_eq!(first.lockfile_dependencies.len(), 1);
        assert_eq!(first.lockfile_dependencies[0].graph.edges_written, 1);
        assert_eq!(first.windows_closed, 0, "nothing to close on first ingest");

        // Unchanged surfaces at the next band are left open: nothing closes,
        // nothing is written.
        let unchanged = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("an unchanged re-ingest");
        assert_eq!(
            (unchanged.windows_closed, unchanged.nodes_written),
            (0, 0),
            "{unchanged:?}"
        );

        // Changed surfaces at the next committed band: surface + deps nodes
        // re-mint at stable ids → UPSERT, band-2 windows close forward-only,
        // no collision.
        std::fs::write(
            p.join("Cargo.lock"),
            "[[package]]\nname = \"root\"\nversion = \"1.0.0\"\ndependencies = [\"a\"]\n\n[[package]]\nname = \"a\"\nversion = \"1.0.1\"\n",
        )
        .expect("Cargo.lock");
        std::fs::write(p.join(".github/workflows/ci.yml"), "name: ci2\n").expect("ci.yml");
        std::fs::write(p.join("Dockerfile"), "FROM scratch\nUSER 1\n").expect("Dockerfile");
        let second = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(3).unwrap())
            .await
            .expect("re-ingest must not DuplicateNodeId on surface/deps nodes");
        assert_eq!(second.lockfile_dependencies.len(), 1);
        assert!(
            second.windows_closed > 0,
            "re-ingest closes the prior band's windows (real time-travel): {second:?}"
        );
    }

    fn lockfile_fixture(rel: &str) -> Vec<u8> {
        let path = Utf8Path::new(hylla_config::source_root::test_package_dir_str())
            .join("../hylla-deps/tests/fixtures/lockfiles")
            .join(rel);
        std::fs::read(&path).unwrap_or_else(|e| panic!("read fixture {path}: {e}"))
    }

    /// End to end: `yarn.lock`, `go.sum` and `poetry.lock`
    /// become dependency data, and each file the declared skip list drops is
    /// named in the report beside the list that dropped it.
    #[tokio::test]
    async fn new_lockfiles_become_dependency_data_and_skipped_files_are_reported() {
        let dir = TempDir::new().expect("tempdir");
        let p = dir.path();
        for (at, fixture) in [
            ("web/yarn.lock", "yarn-v1/yarn.lock"),
            ("svc/go.sum", "go/go.sum"),
            ("py/poetry.lock", "poetry/poetry.lock"),
        ] {
            let path = p.join(at);
            std::fs::create_dir_all(path.parent().unwrap()).expect("mkdir");
            std::fs::write(path, lockfile_fixture(fixture)).expect("write lockfile");
        }
        std::fs::create_dir_all(p.join("vendor")).expect("mkdir vendor");
        std::fs::write(p.join("vendor/lib.go"), "package lib\n").expect("vendored file");
        std::fs::write(p.join("logo.png"), [0x89, b'P', b'N', b'G']).expect("binary");
        std::fs::write(p.join("lib.rs"), "pub fn f() -> i32 {\n    1\n}\n").expect("lib.rs");
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/new-lockfiles", "main").unwrap();

        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let report = embedding_pipeline(storage, blobs)
            .ingest(&root, artifact, Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");

        let mut graphs: Vec<(&str, &str, u64, u64)> = report
            .lockfile_dependencies
            .iter()
            .map(|r| {
                (
                    r.path.as_str(),
                    r.ecosystem.as_str(),
                    r.graph.packages_written,
                    r.graph.edges_written,
                )
            })
            .collect();
        graphs.sort_unstable();
        assert_eq!(
            graphs,
            vec![
                ("py/poetry.lock", "pypi", 4, 2),
                ("svc/go.sum", "go", 4, 0),
                ("web/yarn.lock", "npm", 9, 7),
            ]
        );

        assert_eq!(
            not_read_as(&report, crate::not_read::NotReadReason::SkipList),
            ["logo.png", "vendor/lib.go"]
        );
        assert_eq!(
            not_read_as(&report, crate::not_read::NotReadReason::DependencyData),
            ["py/poetry.lock", "svc/go.sum", "web/yarn.lock"],
            "every new lockfile is reported as read another way"
        );
        assert_eq!(
            report.skip_list.declared.as_deref(),
            Some(&SkipList::shipped()),
            "the report names the list that governed"
        );
    }

    /// End to end: a lockfile its reader refuses (an unread format version,
    /// a binary `bun.lockb`, a malformed file) never stops the ingest. Each
    /// keeps its node and is named in the report with the reader and the reason;
    /// a readable lockfile beside them is read whole.
    #[tokio::test]
    async fn a_refused_lockfile_warns_and_the_ingest_goes_on() {
        let refused: [(&str, &[u8], &str); 6] = [
            (
                "old/pnpm-lock.yaml",
                b"lockfileVersion: 5.4\n\npackages: {}\n",
                "Pnpm",
            ),
            (
                "bin/bun.lockb",
                b"#!/usr/bin/env bun\nbun-lockfile-format-v0\n\x00\x01\xff",
                "Bun",
            ),
            ("new/Cargo.lock", b"version = 9\n", "Cargo"),
            (
                "py/poetry.lock",
                b"[metadata]\nlock-version = \"3.0\"\n",
                "Poetry",
            ),
            ("npm/npm-shrinkwrap.json", br#"{ "packages": {} }"#, "Npm"),
            (
                "bad/yarn.lock",
                b"left-pad@^1.0.0:\n  resolved \"x\"\n",
                "Yarn",
            ),
        ];
        let dir = TempDir::new().expect("tempdir");
        for (at, body, _) in &refused {
            let path = dir.path().join(at);
            std::fs::create_dir_all(path.parent().unwrap()).expect("mkdir");
            std::fs::write(path, body).expect("write lockfile");
        }
        std::fs::create_dir_all(dir.path().join("svc")).expect("mkdir");
        std::fs::write(dir.path().join("svc/go.sum"), lockfile_fixture("go/go.sum"))
            .expect("write go.sum");
        std::fs::write(dir.path().join("lib.rs"), "pub fn f() -> i32 {\n    1\n}\n")
            .expect("lib.rs");
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/refused-lockfiles", "main").unwrap();

        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let report = embedding_pipeline(storage.clone(), blobs)
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("a refused lockfile does not stop the ingest");

        for (at, _, reader) in &refused {
            let entry = report
                .lockfile_dependencies
                .iter()
                .find(|r| r.path == *at)
                .unwrap_or_else(|| panic!("{at} is in the report"));
            let why = entry.not_read.as_ref();
            assert!(why.is_some_and(|w| w.reader == *reader), "{at}: {why:?}");
            assert_eq!(entry.graph, hylla_deps::DepGraphReport::default(), "{at}");
        }
        let lockb = report
            .lockfile_dependencies
            .iter()
            .find(|r| r.path == "bin/bun.lockb")
            .and_then(|r| r.not_read.as_ref())
            .map(|w| w.reason.as_str())
            .unwrap_or_default();
        assert!(
            lockb.contains("bun install --save-text-lockfile"),
            "{lockb}"
        );
        let go = report
            .lockfile_dependencies
            .iter()
            .find(|r| r.path == "svc/go.sum")
            .expect("go.sum report");
        assert_eq!((&go.not_read, go.graph.packages_written), (&None, 4));

        let mut lockfile_nodes: Vec<String> = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            let node = node.expect("node row");
            if node.core.kind.starts_with("build.Lockfile.") {
                lockfile_nodes.push(node.core.locator.expect("locator").file_path.into_string());
            }
        }
        lockfile_nodes.sort();
        let mut want: Vec<String> = refused.iter().map(|(at, _, _)| (*at).to_owned()).collect();
        want.push("svc/go.sum".to_owned());
        want.sort();
        assert_eq!(lockfile_nodes, want, "every lockfile keeps its node");
    }

    /// The developer's rule: a lock file is never embedded or summarized,
    /// only navigated. An ingest of a lock file of each kind family, on the
    /// embedding pipeline at a split size each lock file exceeds, sends no byte
    /// of any of them to the provider, splits none of them, and plans no
    /// vector for a lock file or a package node.
    #[tokio::test]
    async fn no_lock_file_byte_reaches_the_embedding_provider() {
        let locks: [(&str, Vec<u8>); 10] = [
            ("Cargo.lock", lockfile_fixture("cargo/lock.toml")),
            (
                "npm/package-lock.json",
                br#"{ "lockfileVersion": 3, "packages": { "": { "name": "app", "version": "1.0.0", "dependencies": { "left-pad": "^1.3.0" } }, "node_modules/left-pad": { "version": "1.3.0", "resolved": "https://registry.npmjs.org/left-pad/-/left-pad-1.3.0.tgz" } } }"#
                    .to_vec(),
            ),
            (
                "pnpm/pnpm-lock.yaml",
                lockfile_fixture("pnpm-tool-only/lock.yaml"),
            ),
            ("yarn/yarn.lock", lockfile_fixture("yarn-berry-real/yarn.lock")),
            ("bun/bun.lock", lockfile_fixture("bun/bun.lock")),
            ("go/go.sum", lockfile_fixture("go/go.sum")),
            ("poetry/poetry.lock", lockfile_fixture("poetry/poetry.lock")),
            (
                "uv/uv.lock",
                b"version = 1\n\n[[package]]\nname = \"app\"\nversion = \"1.0.0\"\nsource = { virtual = \".\" }\ndependencies = [{ name = \"six\" }]\n\n[[package]]\nname = \"six\"\nversion = \"1.17.0\"\nsource = { registry = \"https://pypi.org/simple\" }\nsdist = { url = \"https://files.pythonhosted.org/packages/six-1.17.0.tar.gz\" }\n"
                    .to_vec(),
            ),
            (
                "pdm/pdm.lock",
                b"[metadata]\ngroups = [\"default\"]\nstrategy = [\"inherit_metadata\"]\nlock_version = \"4.5.0\"\ncontent_hash = \"sha256:0000000000000000000000000000000000000000000000000000000000000000\"\n\n[[package]]\nname = \"six\"\nversion = \"1.17.0\"\nrequires_python = \">=2.7\"\nsummary = \"Python 2 and 3 compatibility utilities\"\ngroups = [\"default\"]\n"
                    .to_vec(),
            ),
            ("pipenv/Pipfile.lock", lockfile_fixture("pipenv/Pipfile.lock")),
        ];
        const SPLIT_CHARS: usize = 120;
        let dir = TempDir::new().expect("tempdir");
        for (at, body) in &locks {
            assert!(body.len() > SPLIT_CHARS, "{at} exceeds the split size");
            let path = dir.path().join(at);
            std::fs::create_dir_all(path.parent().unwrap()).expect("mkdir");
            std::fs::write(path, body).expect("write lockfile");
        }
        std::fs::write(
            dir.path().join("lib.rs"),
            "pub fn only_code_is_embedded() -> u32 {\n    7\n}\n",
        )
        .expect("lib.rs");
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/locks-never-embedded", "main").unwrap();

        let (runtime, calls) =
            crate::testing::recording_runtime(crate::testing::MODEL, "", FallbackPolicy::Split);
        let runtime = runtime
            .with_split_size(std::num::NonZeroUsize::new(SPLIT_CHARS).unwrap())
            .expect("split size under the cap");
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage.clone(), blobs)
            .with_content_embedding(runtime)
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");

        let inputs: Vec<String> = calls
            .lock()
            .expect("calls")
            .iter()
            .flatten()
            .cloned()
            .collect();
        assert!(
            inputs.iter().any(|i| i.contains("only_code_is_embedded")),
            "the code reached the provider, so the provider was asked: {inputs:?}"
        );
        for (at, body) in &locks {
            let text = String::from_utf8_lossy(body);
            let first_line = text.lines().find(|l| l.trim().len() >= 8).expect("a line");
            for input in &inputs {
                assert!(
                    !text.contains(input.as_str()) && !input.contains(first_line),
                    "bytes of {at} reached the provider: {input:?}"
                );
            }
        }
        assert!(
            report.content_splits.units.is_empty(),
            "no lock file is split for embedding: {:?}",
            report.content_splits.units
        );

        let ineligible: HashMap<String, crate::report::EmbeddingOmissionReason> = report
            .embedding
            .ineligible()
            .expect("the content pass ran")
            .iter()
            .map(|o| (o.node().to_owned(), o.reason()))
            .collect();
        let mut lock_nodes = 0;
        let mut package_nodes = 0;
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            let node = node.expect("node row");
            let kind = node.core.kind.as_str();
            let id = node.core.id.to_string();
            if kind.starts_with("build.Lockfile.") {
                lock_nodes += 1;
                assert_eq!(
                    ineligible.get(&id),
                    Some(&crate::report::EmbeddingOmissionReason::LockFile),
                    "{id} ({kind}) is refused as a lock file"
                );
            } else if kind.starts_with("deps.") {
                package_nodes += 1;
                assert_eq!(
                    ineligible.get(&id),
                    Some(&crate::report::EmbeddingOmissionReason::NoContent),
                    "{id} ({kind}) carries no text, so it is planned no vector"
                );
            }
        }
        assert_eq!(lock_nodes, locks.len(), "every lock file keeps its node");
        assert!(package_nodes > 0, "the readable locks gave package nodes");
    }

    /// The developer's rule: a lock file is never embedded. A store an older
    /// build embedded still holds an open vector on its lock file node; an
    /// ingest that finds the lock file unchanged closes that vector row. The
    /// test reads the store's vector rows for the node, not a search: a
    /// default search leaves the background kinds out, lock files among them,
    /// so it would pass with or without the row.
    #[tokio::test]
    async fn a_kept_lock_file_does_not_keep_an_older_builds_vector() {
        use hylla_storage::{EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite};

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(
            dir.path().join("Cargo.lock"),
            lockfile_fixture("cargo/lock.toml"),
        )
        .expect("write Cargo.lock");
        std::fs::write(dir.path().join("lib.rs"), "pub fn f() -> i32 {\n    1\n}\n")
            .expect("write lib.rs");
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/lock-vector-closes", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = embedding_store().await;
        let (_, blob_dir) = blob_store();
        let pipeline = || {
            embedding_pipeline(
                storage.clone(),
                FsBlobStore::new(
                    Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8"),
                ),
            )
        };
        pipeline()
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("first ingest");

        // What an older build left: the same open lock file row, embedded.
        // The store embeds only an eligible row, so the vector is written
        // while the row reads as code, and the lock file row is put back.
        let lock_id = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("Cargo.lock")
            .build();
        let lock = storage.get_node(&scope, &lock_id).await.expect("lock node");
        let mut as_code = lock.clone();
        as_code.core.kind = "code.Function".into();
        let apply_row = |node: Node| ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![node],
            edges: Vec::new(),
        };
        storage
            .apply(apply_row(as_code.clone()))
            .await
            .expect("row as code");
        let vector = crate::testing::text_vector("Cargo.lock");
        let index = Storage::vector(&storage).expect("vector capability");
        index
            .apply_embedding_outcomes(
                &scope,
                vec![EmbeddingWrite {
                    node_id: lock_id.clone(),
                    facet: EmbeddingFacet::Content,
                    expected_snapshot_start: lock.version.snapshot_start,
                    expected_content_fingerprint: as_code.core.content_fingerprint(),
                    outcome: EmbeddingOutcome::Embedded(vector.clone()),
                }],
            )
            .await
            .expect("plant the vector");
        storage.apply(apply_row(lock)).await.expect("row back");
        let open_at_head = || {
            index.vectors_open_at(
                &scope,
                std::slice::from_ref(&lock_id),
                Snapshot::committed(2).unwrap(),
            )
        };
        let before = open_at_head().await.expect("read");
        assert_eq!(
            before,
            vec![lock_id.clone()],
            "the planted vector row is open on the lock file, and would stay open at the next build"
        );

        let second = pipeline()
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("second ingest");
        assert!(
            second.unchanged.nodes > 0,
            "the unchanged tree keeps its rows: {second:?}"
        );
        let open = open_at_head().await.expect("read");
        assert!(
            open.is_empty(),
            "no open vector row on the lock file at HEAD: {open:?}"
        );
    }

    /// An edit to one of two functions in a file restates the whole file, but
    /// the sibling whose text is the same keeps its vector: the provider is
    /// not asked for it again, and its new row holds the old vector's bytes.
    /// The edited function is still embedded.
    #[tokio::test]
    async fn an_unchanged_sibling_keeps_its_vector_without_a_provider_call() {
        use hylla_storage::EmbeddingFacet;

        let lib = |edited_body: &str| {
            format!(
                "pub fn kept() -> i32 {{\n    1\n}}\n\npub fn edited() -> i32 {{\n    {edited_body}\n}}\n"
            )
        };
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), lib("2")).expect("write lib.rs");
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/unchanged-sibling-vector", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = embedding_store().await;
        let (_, blob_dir) = blob_store();
        // Each ingest's provider answers under its own salt, so a vector made
        // again differs from the one the first ingest made.
        let ingest = |salt: &'static str, at: i64| {
            let (runtime, inputs) =
                crate::testing::recording_text_embedding_runtime(crate::testing::MODEL, salt);
            let pipeline = pipeline(
                storage.clone(),
                FsBlobStore::new(
                    Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8"),
                ),
            )
            .with_content_embedding(runtime)
            .with_embedding_units(crate::testing::shipped_embedding_units());
            let root = root.clone();
            let artifact = artifact.clone();
            async move {
                pipeline
                    .ingest(&root, artifact, Snapshot::committed(at).unwrap())
                    .await
                    .expect("ingest");
                inputs.lock().expect("inputs").concat()
            }
        };
        // The open row named `name` that holds a content vector at
        // snapshot 2, with that vector. A function's name may also name rows
        // that are never embedded, so the one with the vector is found.
        let embedded_row = |name: &'static str| {
            let storage = storage.clone();
            let scope = scope.clone();
            async move {
                let rows: Vec<Node> = node_rows(&storage, &scope, None)
                    .await
                    .into_iter()
                    .filter(|n| n.core.name == name && n.version.is_open())
                    .collect();
                let ids: Vec<NodeId> = rows.iter().map(|n| n.core.id.clone()).collect();
                let index = Storage::vector(&storage).expect("vector capability");
                let mut read = index
                    .open_vectors_at(
                        &scope,
                        EmbeddingFacet::Content,
                        &ids,
                        Snapshot::committed(2).unwrap(),
                    )
                    .await
                    .expect("read vectors");
                assert_eq!(
                    read.len(),
                    1,
                    "one open content vector on the `{name}` rows {ids:?}: {read:?}"
                );
                let vector = read.remove(0);
                let row = rows
                    .into_iter()
                    .find(|n| n.core.id == vector.node_id)
                    .expect("the vector's row");
                (row, vector)
            }
        };

        let first_inputs = ingest("first:", 1).await;
        let kept_input = first_inputs
            .iter()
            .find(|i| i.contains("fn kept") && !i.contains("fn edited"))
            .unwrap_or_else(|| panic!("the first ingest embeds `kept`: {first_inputs:?}"))
            .clone();

        std::fs::write(dir.path().join("lib.rs"), lib("3")).expect("edit lib.rs");
        let second_inputs = ingest("second:", 2).await;

        assert!(
            !second_inputs.contains(&kept_input),
            "the unchanged sibling reached the provider again ({} inputs): {second_inputs:?}",
            second_inputs.len()
        );
        let edited_input = second_inputs
            .iter()
            .find(|i| i.contains("fn edited") && i.contains("    3\n") && !i.contains("fn kept"))
            .unwrap_or_else(|| panic!("the edited function is embedded again: {second_inputs:?}"))
            .clone();

        let (kept, kept_vector) = embedded_row("kept").await;
        assert_eq!(
            kept.version.snapshot_start,
            Snapshot::committed(2).unwrap(),
            "the edited file is restated whole, so `kept` gets a new row"
        );
        assert_eq!(
            kept_vector.snapshot_start,
            Snapshot::committed(2).unwrap(),
            "the vector belongs to the new row"
        );
        assert_eq!(
            kept_vector.embedding,
            Some(crate::testing::text_vector(&format!("first:{kept_input}"))),
            "the sibling's new row holds the vector the first ingest made"
        );
        let (_, edited_vector) = embedded_row("edited").await;
        assert_eq!(
            edited_vector.embedding,
            Some(crate::testing::text_vector(&format!(
                "second:{edited_input}"
            ))),
            "the edited function's vector is made from its new text"
        );
    }

    /// Whether a re-ingest asks the provider again for a function whose own
    /// text did not change, as one table. Each step writes `lib.rs` and
    /// ingests it at the next snapshot under its model, at the same width;
    /// every step edits `edited`, so the file is restated each time. On the
    /// last step `kept`'s input reaches the provider exactly when the case
    /// says.
    #[tokio::test]
    async fn a_restated_node_reaches_the_provider_only_when_its_base_vector_cannot_be_reused() {
        const OTHER_MODEL: &str = "hylla-ingest-test-other-embedding-model";
        let model = crate::testing::MODEL;
        let step =
            |kept: &'static str, edited: &'static str, model: &'static str| (kept, edited, model);
        let cases = [
            (
                "same declaration, text unchanged",
                vec![step("1", "2", model), step("1", "3", model)],
                false,
            ),
            (
                "another model at the same width",
                vec![step("1", "2", model), step("1", "3", OTHER_MODEL)],
                true,
            ),
            (
                "the vector for this text belongs to an older closed row",
                vec![
                    step("1", "2", model),
                    step("5", "3", model),
                    step("1", "4", model),
                ],
                true,
            ),
        ];
        let kept_alone = |i: &String| i.contains("fn kept") && !i.contains("fn edited");
        let edited_alone = |i: &String| i.contains("fn edited") && !i.contains("fn kept");
        for (case, steps, want_sent) in cases {
            let dir = TempDir::new().expect("tempdir");
            let root = utf8_root(&dir);
            let artifact = ArtifactRef::new("github.com/me/content-reuse-cases", "main").unwrap();
            let storage = embedding_store().await;
            let (blobs, _blob_dir) = blob_store();
            let mut last = Vec::new();
            for (at, (kept, edited, model)) in (1_i64..).zip(steps) {
                std::fs::write(
                    dir.path().join("lib.rs"),
                    format!(
                        "pub fn kept() -> i32 {{\n    {kept}\n}}\n\npub fn edited() -> i32 {{\n    {edited}\n}}\n"
                    ),
                )
                .expect("write lib.rs");
                let (runtime, inputs) = crate::testing::recording_text_embedding_runtime(model, "");
                pipeline(storage.clone(), blobs.clone())
                    .with_content_embedding(runtime)
                    .with_embedding_units(crate::testing::shipped_embedding_units())
                    .ingest(&root, artifact.clone(), Snapshot::committed(at).unwrap())
                    .await
                    .unwrap_or_else(|error| panic!("{case}: ingest {at}: {error}"));
                last = inputs.lock().expect("inputs").concat();
                if at == 1 {
                    assert!(
                        last.iter().any(kept_alone),
                        "{case}: the first ingest embeds `kept`: {last:?}"
                    );
                }
            }
            assert!(
                last.iter().any(edited_alone),
                "{case}: the edited function is embedded: {last:?}"
            );
            assert_eq!(
                last.iter().any(kept_alone),
                want_sent,
                "{case}: whether `kept` reached the provider: {last:?}"
            );
        }
    }

    /// `f` holds a summary and `g`, which it calls, changes. `f` is written
    /// again with no summary, but its own text is the same: its new row keeps
    /// its content vector, and the provider is not asked for it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_summarised_caller_whose_own_text_is_unchanged_keeps_its_content_vector() {
        use hylla_storage::EmbeddingFacet;

        let (runtime, inputs) =
            crate::testing::recording_text_embedding_runtime(crate::testing::MODEL, "");
        let (storage, artifact, _) = ingest_a_callee_edit_under(Some(runtime), &["f"], None).await;
        let scope = Scope::Artifact(artifact.clone());
        let again = Snapshot::committed(2).unwrap();
        let f = storage
            .get_node(&scope, &dependant_unit(&artifact, "f"))
            .await
            .expect("f");
        assert_eq!(f.version.snapshot_start, again, "f's summary is at stake");

        // Each ingest's inputs ride one request; the second ingest's is the
        // first that holds the new `g`.
        let calls = inputs.lock().expect("inputs").clone();
        let new_g = "pub fn g() -> i32 {\n    2\n}";
        let second = calls
            .iter()
            .position(|call| call.iter().any(|i| i.contains(new_g)))
            .unwrap_or_else(|| panic!("the second ingest embeds the new g: {calls:?}"));
        let f_text = "pub fn f() -> i32 {\n    crate::b::g()\n}";
        assert!(
            calls[..second].iter().flatten().any(|i| i.contains(f_text)),
            "the first ingest embeds f: {calls:?}"
        );
        let asked_again: Vec<&String> = calls[second..]
            .iter()
            .flatten()
            .filter(|i| i.contains(f_text))
            .collect();
        assert!(
            asked_again.is_empty(),
            "f's own text is unchanged, yet it reached the provider again: {asked_again:?}"
        );
        let index = Storage::vector(&storage).expect("vector capability");
        let read = index
            .open_vectors_at(
                &scope,
                EmbeddingFacet::Content,
                std::slice::from_ref(&f.core.id),
                again,
            )
            .await
            .expect("read vectors");
        assert_eq!(
            read.iter().map(|v| v.snapshot_start).collect::<Vec<_>>(),
            vec![again],
            "f's new row holds a content vector"
        );
    }

    /// The files `report` names as left out for `reason`, in report order.
    fn not_read_as(report: &IngestReport, reason: crate::not_read::NotReadReason) -> Vec<&str> {
        report
            .not_read
            .groups
            .iter()
            .filter(|g| g.reason == reason)
            .flat_map(|g| g.files.iter().map(|f| f.as_str()))
            .collect()
    }

    /// A declared list replaces the seed: what it names is skipped and
    /// reported, and what only the seed named is ingested.
    #[tokio::test]
    async fn a_declared_skip_list_governs_and_is_reported_as_declared() {
        let dir = TempDir::new().expect("tempdir");
        let p = dir.path();
        std::fs::write(p.join("notes.md"), "# notes\n").expect("notes.md");
        std::fs::create_dir_all(p.join("build")).expect("mkdir build");
        std::fs::write(p.join("build/readme.md"), "# built\n").expect("build/readme.md");
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/declared-skip", "main").unwrap();
        let declared = SkipList::from_literals(&["notes.md"], &[], &[]);

        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let report = embedding_pipeline(storage, blobs)
            .with_skip_list(declared.clone())
            .ingest(&root, artifact, Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");

        assert_eq!(
            not_read_as(&report, crate::not_read::NotReadReason::SkipList),
            ["notes.md"]
        );
        assert_eq!(report.skip_list.declared.as_deref(), Some(&declared));
        assert_eq!(report.files_walked, 1, "build/readme.md is walked now");
    }

    /// Code ingested with no language server — possible only where its
    /// declaration says it needs none — gets its nodes and NO cross-file edge.
    ///
    /// The fixture carries a real in-corpus Go import, which the deleted static
    /// resolver bound to a file edge. Both halves matter: the edge count alone
    /// would pass on an ingest that built nothing. Undeclared code cannot reach
    /// here — it refuses — so the absence report's naming half is held by
    /// `the_absence_report_exempts_exactly_the_languages_declared_to_need_no_server`.
    #[tokio::test]
    async fn serverless_code_gets_no_cross_file_edge() {
        let dir = TempDir::new().expect("tempdir");
        let p = dir.path();
        std::fs::write(p.join("go.mod"), "module example.com/root\n\ngo 1.22\n")
            .expect("root go.mod");
        std::fs::write(
            p.join("main.go"),
            "package main\n\nimport \"example.com/root/sub\"\n\nfunc main() { sub.Lib() }\n",
        )
        .expect("main.go");
        std::fs::create_dir_all(p.join("sub")).expect("mkdir sub");
        std::fs::write(p.join("sub/lib.go"), "package sub\n\nfunc Lib() {}\n").expect("lib.go");
        let root = utf8_root(&dir);

        let artifact = ArtifactRef::new("github.com/me/unserved", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        // Go declared as needing no server: the one way its code ingests with
        // none. Only Go is declared, so the call leaves `go.mod` out.
        let pl = pipeline(storage, blobs)
            .with_structural_only()
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                LanguageServers::default().with_language_requirements([("go".to_owned(), false)]),
            )
            .with_call_ignore(CallIgnore::new(&["go.mod"]).expect("pattern"));
        let report = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest a tree whose language declares no server");

        assert!(
            report.unserved_languages.is_empty(),
            "go declared it needs no server, so it lost nothing: {report:?}"
        );

        // The ingest really built the files whose edges are being asserted absent.
        assert_eq!(report.files_ingested, 2, "both .go files: {report:?}");

        let mut cross: Vec<String> = Vec::new();
        let mut rows = observer.edges(hylla_model::EdgeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            let edge = edge.expect("edge row");
            if let Some(kind) = edge.relation_kind.as_deref()
                && matches!(kind, "imports" | "references" | "calls" | "implements")
            {
                cross.push(format!(
                    "{kind}: {} -> {}",
                    edge.from.as_str(),
                    edge.to.as_str()
                ));
            }
        }
        assert!(
            cross.is_empty(),
            "an unserved language may carry no cross-file edge: {cross:?}"
        );
    }

    /// Every shipped language declaring `requires_server: false` is exempt from
    /// the absence report, and every other language is named — read off the
    /// shipped declaration and `Lang::ALL`, never a list written here, so a
    /// grammar added tomorrow with a serverless declaration is exempt without
    /// anyone editing `unserved_languages`.
    ///
    /// The second half is the positive control: an exemption that swallowed
    /// everything would pass the first half alone.
    #[test]
    fn the_absence_report_exempts_exactly_the_languages_declared_to_need_no_server() {
        let requirements =
            hylla_settings::shipped_language_requirements().expect("shipped seed parses");
        let servers = LanguageServers::default().with_language_requirements(requirements.clone());
        let walked: Vec<walker::WalkedFile> = bage::parser::Lang::ALL
            .into_iter()
            .map(|lang| walker::WalkedFile {
                path: Utf8PathBuf::from(format!("f.{}", lang.name())),
                route: Route::Bage(lang),
            })
            .collect();

        let reported: Vec<String> = unserved_languages(&walked, &[], &servers)
            .into_iter()
            .map(|u| u.language)
            .collect();
        let (exempt, named): (Vec<&str>, Vec<&str>) = bage::parser::Lang::ALL
            .into_iter()
            .map(bage::parser::Lang::name)
            .partition(|name| requirements.get(*name) == Some(&false));

        assert!(!exempt.is_empty() && !named.is_empty(), "{requirements:?}");
        for language in exempt {
            assert!(
                !reported.contains(&language.to_string()),
                "`{language}` declares it needs no server, so it lost no cross-file edge: \
                 {reported:?}"
            );
        }
        for language in named {
            assert!(
                reported.contains(&language.to_string()),
                "`{language}` is not declared serverless, so its missing edges must be named: \
                 {reported:?}"
            );
        }
    }

    async fn node_rows(
        storage: &SqliteStorage,
        scope: &Scope,
        snapshot: Option<hylla_model::SnapshotPredicate>,
    ) -> Vec<Node> {
        use futures::StreamExt;

        SqliteStorage::nodes(
            storage,
            hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                snapshot,
                ..Default::default()
            },
        )
        .map(|row| row.expect("stream node"))
        .collect()
        .await
    }

    /// Every COMMITTED row of the scope, OPEN OR CLOSED. `snapshot: None` reads
    /// `snapshot_end IS NULL`, so a closed historical row escapes it entirely and
    /// a nothing-was-published assertion built on it proves only that nothing
    /// stayed open at HEAD.
    async fn all_committed_rows(storage: &SqliteStorage, scope: &Scope) -> Vec<Node> {
        node_rows(
            storage,
            scope,
            Some(hylla_model::SnapshotPredicate::AtOrAfter(
                Snapshot::committed(0).expect("band zero"),
            )),
        )
        .await
    }

    /// Rows STAMPED in the working band, not merely open at that snapshot: a
    /// committed row stays open across it and would mask the residue sweep.
    async fn stranded_working_rows(storage: &SqliteStorage, scope: &Scope, at: Snapshot) -> usize {
        node_rows(storage, scope, Some(hylla_model::SnapshotPredicate::at(at)))
            .await
            .iter()
            .filter(|node| node.version.snapshot_start.is_working())
            .count()
    }

    /// EMBEDDINGS REQUIRED: eligible content with no declaration is invalid
    /// input, and the rejection precedes every node write.
    #[tokio::test]
    async fn vectorless_eligible_content_is_rejected_with_zero_nodes_published() {
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "pub fn f() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/vectorless-eligible", "main").unwrap();
        let storage = store().await;
        let (blobs, _bd) = blob_store();
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages());

        let error = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("eligible content without a declaration must be rejected");
        assert!(
            matches!(
                error,
                // The file node and `f`'s declaration: an EXACT count, because a
                // merely-positive one leaves a miscount green.
                IngestError::MissingEmbeddingDeclaration { eligible_nodes } if eligible_nodes == 2
            ),
            "{error:?}"
        );
        assert_eq!(
            all_committed_rows(&storage, &Scope::Artifact(artifact))
                .await
                .len(),
            0,
            "a rejected ingest publishes no node, closed history included"
        );
    }

    /// The invariant keys on ELIGIBLE CONTENT, never on a row count: a NONEMPTY
    /// candidate whose every node is structurally ineligible publishes, with no
    /// vectors, and that is valid. The fixture must carry real nodes — an empty
    /// walk would satisfy the guard trivially and lock nothing about
    /// eligibility. Locks the vectorless RECEIPT SHAPE off an executed pipeline:
    /// a constructor test asserts DECLARED behaviour and stays green when ingest
    /// selects the wrong receipt variant.
    #[tokio::test]
    async fn vectorless_eligible_free_candidate_publishes_without_vectors() {
        let dir = TempDir::new().expect("tempdir");
        // An empty markdown file: one file node, no section and no chunk, zero
        // eligible. A file with text gives that text a chunk, which is eligible.
        std::fs::write(dir.path().join("README.md"), "").expect("write fixture");
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/vectorless-eligible-free", "main").unwrap();
        let dimension = NonZeroU32::new(2).unwrap();
        let storage = vector_store(dimension).await;
        let (blobs, _bd) = blob_store();
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages());

        let report = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("a candidate with nothing embeddable stays publishable");
        // Two nodes: the file node, plus the artifact node every ingest mints.
        // Both are contentless here, so neither is eligible.
        assert_eq!(report.files_ingested, 1, "{report:?}");
        assert_eq!(report.nodes_written, 2, "{report:?}");
        assert!(report.embedding.is_vectorless(), "{report:?}");
        assert_eq!(report.embedding.nodes_seen(), Some(2), "{report:?}");
        assert_eq!(report.embedding.prepared_count(), None, "{report:?}");
        assert_eq!(report.embedding.embedded(), None, "{report:?}");
        assert_eq!(
            all_committed_rows(&storage, &Scope::Artifact(artifact.clone()))
                .await
                .len(),
            2,
            "the ineligible candidate is published, not rejected"
        );
        // k exceeds the expected row count; count(*) on node_embeddings is banned.
        let hits = Storage::vector(&storage)
            .expect("vector capability")
            .top_k(
                &[0.0, 0.0],
                NonZeroU32::new(2).unwrap(),
                Some(&Scope::Artifact(artifact)),
            )
            .await
            .expect("vector probe");
        assert!(hits.is_empty(), "no eligible content, no vectors: {hits:?}");
    }

    fn eligible_rust_repo() -> TempDir {
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "pub fn f() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        dir
    }

    /// Every open node of the artifact paired with its label, so a failure
    /// names the node that lost it.
    async fn open_labels(storage: &SqliteStorage, artifact: &ArtifactRef) -> Vec<(String, bool)> {
        node_rows(storage, &Scope::Artifact(artifact.clone()), None)
            .await
            .iter()
            .map(|n| (n.core.id.as_str().to_owned(), n.core.structural_only))
            .collect()
    }

    /// A DECLARED structural-only ingest publishes the eligible
    /// content the undeclared path refuses (the control above), with no vector,
    /// and every node, the artifact metadata and the report say so. A second
    /// structural-only ingest over its own graph is allowed.
    #[tokio::test]
    async fn structural_only_graph_is_labelled() {
        let dir = eligible_rust_repo();
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/structural-only", "main").unwrap();
        let storage = vector_store(NonZeroU32::new(2).unwrap()).await;
        let (blobs, _bd) = blob_store();
        let pl = pipeline(storage.clone(), blobs).with_structural_only();

        let report = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("a declared structural-only ingest publishes eligible content");
        assert!(report.embedding.is_vectorless(), "{report:?}");
        assert_eq!(
            report.structural_only,
            Some(crate::report::StructuralOnlyReport::new()),
            "{report:?}"
        );
        let labels = open_labels(&storage, &artifact).await;
        assert_eq!(
            u64::try_from(labels.len()).unwrap(),
            report.nodes_written,
            "every published node is read back: {labels:?}"
        );
        assert_eq!(
            crate::embedding::eligible_content_count(
                &node_rows(&storage, &Scope::Artifact(artifact.clone()), None).await
            ),
            2,
            "the file and `f` carry eligible content, or this proves nothing"
        );
        assert!(
            labels.iter().all(|(_, l)| *l),
            "an unlabelled node: {labels:?}"
        );
        assert!(
            Storage::get_artifact(&storage, &artifact)
                .await
                .expect("artifact metadata")
                .structural_only,
            "the artifact metadata must say it holds no embeddings"
        );
        let hits = Storage::vector(&storage)
            .expect("vector capability")
            .top_k(
                &[0.0, 0.0],
                NonZeroU32::new(8).unwrap(),
                Some(&Scope::Artifact(artifact.clone())),
            )
            .await
            .expect("vector probe");
        assert!(hits.is_empty(), "structural-only wrote a vector: {hits:?}");

        let again = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("structural-only over its own graph is allowed");
        assert!(again.structural_only.is_some(), "{again:?}");
        assert!(
            open_labels(&storage, &artifact)
                .await
                .iter()
                .all(|(_, l)| *l)
        );
    }

    /// Declaring structural-only AND an embedding route is a contradiction the
    /// pipeline refuses before it reads or writes anything.
    #[tokio::test]
    async fn structural_only_with_an_embedding_route_refuses_before_any_write() {
        let dir = eligible_rust_repo();
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/structural-contradiction", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let error = embedding_pipeline(storage.clone(), blobs)
            .with_structural_only()
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("both declarations must refuse");
        assert!(
            matches!(error, IngestError::StructuralOnlyWithEmbedding),
            "{error:?}"
        );
        assert!(
            all_committed_rows(&storage, &Scope::Artifact(artifact))
                .await
                .is_empty()
        );
    }

    /// A structural-only ingest over an EMBEDDED graph refuses before any node
    /// is written, counting the nodes that carry vectors, and the embedded
    /// graph and its metadata stay exactly as they were.
    #[tokio::test]
    async fn structural_only_over_an_embedded_graph_refuses_and_keeps_it() {
        let dir = eligible_rust_repo();
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/structural-over-embedded", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        embedding_pipeline(storage.clone(), blobs)
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("embedded ingest");
        let before = open_labels(&storage, &artifact).await;
        assert!(before.iter().all(|(_, l)| !*l), "{before:?}");

        let (blobs, _bd2) = blob_store();
        let error = pipeline(storage.clone(), blobs)
            .with_structural_only()
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect_err("structural-only must not replace an embedded graph");
        assert!(
            // The file node and `f`: the artifact node carries no content.
            matches!(error, IngestError::StructuralOnlyOverEmbedded { nodes } if nodes == 2),
            "{error:?}"
        );
        assert_eq!(open_labels(&storage, &artifact).await, before);
        let meta = Storage::get_artifact(&storage, &artifact)
            .await
            .expect("artifact metadata");
        assert!(!meta.structural_only, "{meta:?}");
        assert_eq!(meta.latest_version, Snapshot::committed(1).unwrap());
    }

    /// An embedding ingest over a structural-only graph embeds every eligible
    /// node and clears every label, on the nodes and on the artifact.
    #[tokio::test]
    async fn an_embedding_ingest_over_a_structural_graph_clears_every_label() {
        let dir = eligible_rust_repo();
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/embedded-over-structural", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        pipeline(storage.clone(), blobs)
            .with_structural_only()
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("structural-only ingest");
        // Precondition: there are labels to clear.
        assert!(
            open_labels(&storage, &artifact)
                .await
                .iter()
                .all(|(_, l)| *l)
        );
        assert!(
            Storage::get_artifact(&storage, &artifact)
                .await
                .expect("artifact metadata")
                .structural_only
        );

        let (blobs, _bd2) = blob_store();
        let report = embedding_pipeline(storage.clone(), blobs)
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("embedding ingest over a structural graph");
        assert_eq!(report.structural_only, None, "{report:?}");
        let labels = open_labels(&storage, &artifact).await;
        assert!(
            labels.iter().all(|(_, l)| !*l),
            "a label survived: {labels:?}"
        );
        assert!(
            !Storage::get_artifact(&storage, &artifact)
                .await
                .expect("artifact metadata")
                .structural_only
        );
        let hits = Storage::vector(&storage)
            .expect("vector capability")
            .top_k(
                &vec![1.0; crate::testing::dimension().get() as usize],
                NonZeroU32::new(16).unwrap(),
                Some(&Scope::Artifact(artifact)),
            )
            .await
            .expect("vector probe");
        assert!(!hits.is_empty(), "the embedding ingest wrote no vector");
    }

    /// An open edit session OUTRANKS the vectorless-declaration reject, and the
    /// guarantee is ZERO MUTATION rather than merely zero nodes written.
    ///
    /// Both refusals are zero-write, so the ordering decides only WHICH error a
    /// user sees. The session refusal is placed first because it is the one
    /// standing in front of destructive work: a misconfigured embedder can be
    /// fixed and retried, and an erased edit cannot.
    #[tokio::test]
    async fn open_edit_session_outranks_the_vectorless_reject_with_zero_mutation() {
        use futures::StreamExt;

        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("lib.rs"), "pub fn g() -> i32 {\n    2\n}\n")
            .expect("write fixture");
        let root = utf8_root(&dir);
        let artifact =
            ArtifactRef::new("github.com/me/vectorless-eligible-reconcile", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let dimension = NonZeroU32::new(2).unwrap();
        let storage = vector_store(dimension).await;
        let runtime = ContentEmbeddingRuntime::new(
            crate::testing::counting_zero_embedder(TEST_EMBEDDING_MODEL).0,
            GuardConfig {
                max_input_tokens: 8_192,
                margin: 0,
                batch: crate::testing::one_request_limits(),
            },
            TokenCounter::resolve(CL100K_BASE).expect("tokenizer"),
            TEST_EMBEDDING_MODEL,
            dimension,
            FallbackPolicy::Reject,
        )
        .expect("validated runtime");
        let (declared_blobs, _db) = blob_store();
        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, declared_blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(runtime)
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("declared ingest publishes");
        let committed_before = all_committed_rows(&storage, &scope).await.len();

        // An open edit session over the committed band.
        let target = SqliteStorage::nodes(
            &storage,
            hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            },
        )
        .map(|row| row.expect("stream node"))
        .filter(|node| futures::future::ready(node.core.locator.is_some()))
        .next()
        .await
        .expect("a located node to edit");
        let region = target
            .core
            .locator
            .as_ref()
            .expect("located node")
            .region_hash
            .clone();
        storage
            .advance_working(hylla_storage::WorkingAdvance {
                node: target,
                expected_snapshot: Snapshot::committed(1).unwrap(),
                expected_region_hash: region,
            })
            .await
            .expect("open an edit session");
        let working = Snapshot::working(1, 1).expect("working snapshot");
        assert_eq!(
            stranded_working_rows(&storage, &scope, working).await,
            1,
            "the working row exists before the rejected ingest"
        );

        let (blobs, _bd) = blob_store();
        let error = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .ingest(&root, artifact, Snapshot::committed(2).unwrap())
            .await
            .expect_err("a re-ingest over an open edit session must be rejected");
        assert!(
            matches!(error, IngestError::EditSessionOpen { .. }),
            "the session refusal precedes the vectorless reject: {error:?}"
        );
        assert_eq!(
            stranded_working_rows(&storage, &scope, working).await,
            1,
            "the refused ingest swept nothing"
        );
        assert_eq!(
            all_committed_rows(&storage, &scope).await.len(),
            committed_before,
            "the rejected ingest wrote no node, closed history included"
        );
    }

    fn server(command: &str, args: &[&str]) -> LanguageServers {
        LanguageServers::new([(
            "rust".to_owned(),
            vec![crate::lsp::detect::ServerCandidate::new(
                command,
                args.iter().map(|a| (*a).to_owned()).collect(),
            )],
        )])
        .with_language_requirements(shipped_requirements())
    }

    /// The rust server as a fresh install declares it, ready signal included.
    /// Run without that signal, rust-analyzer passes the readiness probe while
    /// it is still loading and then answers every call hierarchy empty, so a
    /// test's edges would depend on how busy the machine is.
    fn rust_analyzer() -> LanguageServers {
        rust_analyzer_declared(|candidate| candidate)
    }

    /// [`rust_analyzer`] with `declare` applied to each shipped candidate.
    /// The test must run in nextest's `real-server` group
    /// ([`crate::testing::assert_in_real_server_group`]).
    fn rust_analyzer_declared(
        declare: impl Fn(crate::lsp::detect::ServerCandidate) -> crate::lsp::detect::ServerCandidate,
    ) -> LanguageServers {
        crate::testing::assert_in_real_server_group();
        shipped_rust_declared(declare)
    }

    /// The shipped rust declaration with `declare` applied to each candidate.
    /// Tests without a real analyzer either refuse at project lookup or
    /// substitute a peer before the plan probes a candidate.
    fn shipped_rust_declared(
        declare: impl Fn(crate::lsp::detect::ServerCandidate) -> crate::lsp::detect::ServerCandidate,
    ) -> LanguageServers {
        let shipped = hylla_settings::shipped_lsp_declarations().expect("shipped seed parses");
        let rust = shipped
            .iter()
            .find(|d| d.language() == "rust")
            .expect("rust ships a server");
        LanguageServers::new([(
            "rust".to_owned(),
            rust.candidates()
                .iter()
                .map(as_declared)
                .map(declare)
                .collect(),
        )])
        .with_root_markers([(
            "rust".to_owned(),
            rust.root_markers().unwrap_or_default().to_vec(),
        )])
        .with_language_requirements(shipped_requirements())
    }

    /// The scripted server answering as `answers` declare, declared as the rust
    /// server with what rust-analyzer's shipped declaration says reshapes its
    /// project, so it is kept warm across a commit as rust-analyzer is.
    fn warm_rust_peer(answers: &[&[String]]) -> LanguageServers {
        let mut candidate = crate::lsp::peer::named_candidate(answers);
        candidate.restart_on = hylla_settings::shipped_lsp_declarations()
            .expect("shipped seed parses")
            .iter()
            .find(|d| d.language() == "rust")
            .expect("rust ships a server")
            .candidates()
            .first()
            .map(|c| as_declared(c).restart_on)
            .expect("one rust candidate");
        LanguageServers::new([("rust".to_owned(), vec![candidate])])
            .with_language_requirements(shipped_requirements())
    }

    /// A settings candidate as the one ingest launches, every member carried.
    fn as_declared(c: &hylla_settings::LspCandidate) -> crate::lsp::detect::ServerCandidate {
        crate::lsp::detect::ServerCandidate {
            peer: None,
            command: c.command.clone(),
            args: c.args.clone(),
            install_hint: c.install_hint.clone(),
            initialization_options: c.initialization_options.clone(),
            send_process_id: c.send_process_id,
            experimental_capabilities: c.experimental_capabilities.clone(),
            ready_signals: c
                .ready_signals
                .iter()
                .map(|s| crate::lsp::detect::ReadySignal {
                    method: s.method.clone(),
                    when: s.when.clone(),
                    mode: match s.mode {
                        hylla_settings::LspReadyMode::Latest => {
                            crate::lsp::detect::ReadyMode::Latest
                        }
                        hylla_settings::LspReadyMode::Once => crate::lsp::detect::ReadyMode::Once,
                    },
                })
                .collect(),
            ready_failures: c
                .ready_failures
                .iter()
                .map(|f| crate::lsp::detect::ReadyFailure {
                    method: f.method.clone(),
                    when: f.when.clone(),
                    message_pointer: f.message_pointer.clone(),
                    mode: crate::lsp::detect::ReadyMode::Latest,
                })
                .collect(),
            missing_executable_patterns: c
                .missing_executable_patterns
                .iter()
                .map(|p| crate::MissingExecutablePattern {
                    prefix: p.prefix.clone(),
                    suffix: p.suffix.clone(),
                })
                .collect(),
            private_home: c.private_home,
            linked_dirs: c
                .workspace
                .as_ref()
                .map(|w| w.linked_dirs.clone())
                .unwrap_or_default(),
            projects: c
                .workspace
                .as_ref()
                .and_then(|w| w.projects.as_ref())
                .map(|p| crate::lsp::detect::ProjectDiscovery {
                    locate: p.locate.clone(),
                    option: p.option.clone(),
                }),
            build_dir: c.workspace.as_ref().and_then(|w| w.build_dir.clone()),
            restart_on: c
                .workspace
                .as_ref()
                .map(|w| w.restart_on.clone())
                .unwrap_or_default(),
            query_bounds: c
                .query_bounds
                .as_ref()
                .map(|b| crate::lsp::detect::QueryBounds {
                    call_timeout: std::time::Duration::from_millis(b.call_timeout_ms),
                    query_deadline: std::time::Duration::from_millis(b.query_deadline_ms),
                    ready_deadline: b.ready_deadline_ms.map(std::time::Duration::from_millis),
                }),
        }
    }

    fn session_bounds(initialize_timeout: std::time::Duration) -> crate::SessionBounds {
        use std::time::Duration;
        crate::SessionBounds {
            initialize_timeout,
            call_timeout: Duration::from_secs(10),
            rename_deadline: Duration::from_secs(10),
            rename_retry: Duration::from_millis(50),
            query_deadline: Duration::from_secs(10),
            query_retry: Duration::from_millis(50),
            ready_deadline: Duration::from_secs(10),
            ready_retry: Duration::from_millis(50),
            shutdown_timeout: Duration::from_secs(2),
            exit_deadline: Duration::from_secs(2),
            exit_poll: Duration::from_millis(20),
            process_id: Some(std::process::id()),
            initialization_options: None,
            experimental_capabilities: None,
            ready_failures: Vec::new(),
            ready_signals: Vec::new(),
            missing_executable_patterns: Vec::new(),
            diagnostic_failures: Vec::new(),
            hover_content_format: crate::SessionBounds::default().hover_content_format,
            stderr_tail_bytes: 16 * 1024,
        }
    }

    fn alive(pid: u32) -> bool {
        std::process::Command::new("kill")
            .args(["-0", &pid.to_string()])
            .stderr(std::process::Stdio::null())
            .status()
            .expect("run kill -0")
            .success()
    }

    /// A one-crate manifest whose library is the root's `lib.rs`: the
    /// shipped rust declaration serves only files under a `Cargo.toml`.
    const ROOT_LIB_MANIFEST: &str = "[package]\nname = \"root_lib\"\nversion = \"0.1.0\"\n\
        edition = \"2021\"\n\n[lib]\npath = \"lib.rs\"\n\n[workspace]\n";

    fn rust_repo() -> (TempDir, Utf8PathBuf) {
        let dir = TempDir::new().expect("tempdir");
        std::fs::write(dir.path().join("Cargo.toml"), ROOT_LIB_MANIFEST).expect("write manifest");
        std::fs::write(dir.path().join("lib.rs"), "pub fn f() -> i32 {\n    1\n}\n")
            .expect("write fixture");
        let root = utf8_root(&dir);
        (dir, root)
    }

    /// The base a test's server workspaces are minted under; its `TempDir` is
    /// returned so it outlives the ingest that fills it.
    fn workspace_base() -> (TempDir, Utf8PathBuf) {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        (dir, root)
    }

    /// A session is needed and no workspace root is declared: a loud refusal,
    /// never a server rooted at the caller's repository.
    #[tokio::test]
    async fn undeclared_workspace_root_refuses_before_any_server_starts() {
        let (_dir, root) = rust_repo();
        let artifact = ArtifactRef::new("github.com/me/no-workspace", "main").unwrap();
        let (blobs, _bd) = blob_store();
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(store().await, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_language_servers(
                Script::Ready
                    .rust()
                    .with_session_bounds(session_bounds(std::time::Duration::from_millis(60)))
                    .with_session_pool_policy(warm(std::time::Duration::from_secs(60))),
            );
        let error = pl
            .ingest(&root, artifact, Snapshot::committed(1).unwrap())
            .await
            .expect_err("undeclared workspace root refuses");
        assert!(
            matches!(
                &error,
                IngestError::LanguageServerSession(
                    LanguageServerSessionError::WorkspaceRootUndeclared { language }
                ) if language == "rust"
            ),
            "{error:?}"
        );
        assert_eq!(pl.session_pool.starts(), 0);
    }

    /// A declared server that never answers `initialize` refuses the ingest
    /// by its declared bound, names language and server, writes nothing, and
    /// leaves no server running.
    #[tokio::test(flavor = "multi_thread")]
    async fn never_ready_server_refuses_with_zero_writes_and_is_closed() {
        let (_dir, root) = rust_repo();
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/never-ready", "main").unwrap();
        let storage = store().await;
        let (blobs, _bd) = blob_store();
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_language_servers(
                server("sleep", &["3600"])
                    .in_workspace_root(workspace)
                    .with_session_bounds(session_bounds(std::time::Duration::from_millis(60)))
                    .with_session_pool_policy(warm(std::time::Duration::from_secs(60))),
            )
            .with_embedding_units(crate::testing::shipped_embedding_units());

        let started = std::time::Instant::now();
        let error = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("a never-ready server refuses the ingest");
        // `sleep` answers neither `initialize` nor `shutdown`, so an orderly
        // close spends the declared shutdown_timeout + exit_deadline before the
        // kill; a dropped session would be killed at once.
        let bounds = session_bounds(std::time::Duration::from_millis(60));
        let elapsed = started.elapsed();
        assert!(
            elapsed >= bounds.shutdown_timeout + bounds.exit_deadline
                && elapsed < std::time::Duration::from_secs(20),
            "close did not run through the declared shutdown bounds: {elapsed:?}"
        );
        let IngestError::LanguageServerSession(LanguageServerSessionError::NotReady {
            servers,
            ..
        }) = &error
        else {
            panic!("expected a NotReady refusal, got {error:?}");
        };
        let named: Vec<_> = servers
            .iter()
            .map(|s| {
                (
                    s.language.as_str(),
                    s.command.as_str(),
                    s.initialize_timeout,
                )
            })
            .collect();
        assert_eq!(
            named,
            [("rust", "sleep", std::time::Duration::from_millis(60))]
        );
        assert!(
            error.to_string().contains("no response after 60ms"),
            "{error}"
        );
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "a refused ingest recorded the artifact"
        );
        assert_eq!(
            all_committed_rows(&storage, &Scope::Artifact(artifact))
                .await
                .len(),
            0
        );
        let spawned = pl.session_pool.spawned();
        assert_eq!(spawned.len(), 1, "one session per (root, language)");
        assert!(
            !alive(spawned[0].0),
            "the refused ingest left `sleep` running"
        );
    }

    fn warm(idle_timeout: std::time::Duration) -> crate::SessionPoolPolicy {
        crate::SessionPoolPolicy {
            idle_timeout,
            max_idle: 4,
            query_parallelism: std::num::NonZeroUsize::MIN,
            query_in_flight: std::num::NonZeroUsize::new(4).expect("nonzero"),
        }
    }

    /// Bounds declared, pool policy not: a loud refusal before any server
    /// starts, never a compiled lifetime.
    #[tokio::test]
    async fn undeclared_session_pool_policy_refuses_before_any_server_starts() {
        let (_dir, root) = rust_repo();
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/no-policy", "main").unwrap();
        let (blobs, _bd) = blob_store();
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(store().await, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_language_servers(
                Script::Ready
                    .rust()
                    .in_workspace_root(workspace)
                    .with_session_bounds(session_bounds(std::time::Duration::from_millis(60))),
            );
        let error = pl
            .ingest(&root, artifact, Snapshot::committed(1).unwrap())
            .await
            .expect_err("undeclared policy refuses");
        assert!(
            matches!(
                &error,
                IngestError::LanguageServerSession(LanguageServerSessionError::PoolPolicyUndeclared { language })
                    if language == "rust"
            ),
            "{error:?}"
        );
        assert_eq!(pl.session_pool.starts(), 0);
    }

    /// Two ingests of one branch through one shared pool reuse one server,
    /// rooted at a checkout of the branch rather than the work tree; the
    /// checkout is let go of when the session closes, kept for the next
    /// ingest of the branch.
    #[tokio::test(flavor = "multi_thread")]
    async fn same_branch_reingest_reuses_its_server_at_its_own_checkout() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        commit_main(
            &root,
            &[
                ("Cargo.toml", ROOT_LIB_MANIFEST),
                ("lib.rs", "pub fn f() -> i32 {\n    1\n}\n"),
            ],
        );
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/reuse", "main").unwrap();
        let pool = crate::LspSessionPool::new();
        let declared = loading_server(std::time::Duration::ZERO, "")
            .in_workspace_root(workspace)
            .with_session_bounds(session_bounds(std::time::Duration::from_secs(30)))
            .with_session_pool_policy(warm(std::time::Duration::from_secs(60)));
        for attempt in 1..=2 {
            let (blobs, _bd) = blob_store();
            let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(store().await, None, blobs)
                .with_language_servers(crate::testing::serverless_languages())
                .with_language_servers(declared.clone())
                .with_embedding_units(crate::testing::shipped_embedding_units())
                .with_session_pool(pool.clone());
            let error = pl
                .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
                .await
                .expect_err("vectorless eligible content refuses after sessions open");
            assert!(
                matches!(error, IngestError::MissingEmbeddingDeclaration { .. }),
                "attempt {attempt}: {error:?}"
            );
        }
        let spawned = pool.spawned();
        assert_eq!(spawned.len(), 1, "the second ingest started its own server");
        let (pid, checkout) = spawned[0].clone();
        let live = std::fs::canonicalize(root.as_std_path()).expect("canonical root");
        assert!(
            !checkout.as_std_path().starts_with(&live),
            "the server was rooted in the work tree: {checkout}"
        );
        assert!(alive(pid) && checkout.exists());
        drop(pool);
        assert!(!alive(pid), "dropping the pool left the server running");
        let lock = checkout.parent().expect("keyed dir").join("lock");
        assert!(
            std::fs::OpenOptions::new()
                .write(true)
                .open(lock.as_std_path())
                .expect("lock file")
                .try_lock()
                .is_ok(),
            "the closed session still holds its checkout"
        );
    }

    /// A session is needed and no bounds are declared: a loud refusal, never
    /// a compiled timeout.
    #[tokio::test]
    async fn undeclared_session_bounds_refuse_before_any_server_starts() {
        let (_dir, root) = rust_repo();
        let artifact = ArtifactRef::new("github.com/me/no-bounds", "main").unwrap();
        let (blobs, _bd) = blob_store();
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(store().await, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_language_servers(Script::Ready.rust());
        let error = pl
            .ingest(&root, artifact, Snapshot::committed(1).unwrap())
            .await
            .expect_err("undeclared bounds refuse");
        assert!(
            matches!(
                &error,
                IngestError::LanguageServerSession(LanguageServerSessionError::BoundsUndeclared { language })
                    if language == "rust"
            ),
            "{error:?}"
        );
        assert_eq!(pl.session_pool.starts(), 0);
    }

    /// A served language the host passed no unit declarations for is refused
    /// before any server starts and before any write; with the declarations
    /// the servers start as before.
    #[tokio::test(flavor = "multi_thread")]
    async fn served_language_without_unit_declarations_refuses_before_any_server_starts() {
        let without_rust = || {
            crate::EmbeddingUnits::new(
                hylla_settings::shipped_unit_rules()
                    .expect("shipped seed parses")
                    .into_iter()
                    .filter(|rules| rules.language() != "rust"),
            )
            .expect("one declaration per language")
        };
        let cases: [(&str, Option<crate::EmbeddingUnits>, bool); 3] = [
            ("no unit declarations", None, true),
            ("declarations without rust", Some(without_rust()), true),
            (
                "the shipped declarations",
                Some(crate::testing::shipped_embedding_units()),
                false,
            ),
        ];
        for (case, units, refused) in cases {
            let (_dir, root) = rust_repo();
            let (_ws, workspace) = workspace_base();
            let artifact = ArtifactRef::new("github.com/me/no-units", "main").unwrap();
            let storage = store().await;
            let pool = crate::LspSessionPool::new();
            let (blobs, _bd) = blob_store();
            let mut pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
                .with_language_servers(crate::testing::serverless_languages())
                .with_language_servers(scripted_at(workspace, warm(std::time::Duration::ZERO)))
                .with_session_pool(pool.clone());
            if let Some(units) = units {
                pl = pl.with_embedding_units(units);
            }
            let error = pl
                .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
                .await
                .expect_err("no embedding runtime is declared, so every case refuses");
            let unit_refusal = matches!(
                &error,
                IngestError::UnitDeclarationsMissing { language } if language == "rust"
            );
            assert_eq!(unit_refusal, refused, "{case}: {error:?}");
            assert_eq!(
                pool.spawned().is_empty(),
                refused,
                "{case}: a refused ingest starts no server, an accepted one starts it"
            );
            assert!(
                pool.spawned().iter().all(|(pid, _)| !alive(*pid)),
                "{case}: a server was left running"
            );
            assert!(
                matches!(
                    Storage::get_artifact(&storage, &artifact).await,
                    Err(StorageError::ArtifactNotFound(_))
                ),
                "{case}: a refused ingest recorded the artifact"
            );
            assert_eq!(
                all_committed_rows(&storage, &Scope::Artifact(artifact))
                    .await
                    .len(),
                0,
                "{case}: a refused ingest wrote rows"
            );
        }
    }

    /// A file of a served language with none of its declared root markers in
    /// any directory from its own up to the root: no server could load it into
    /// a project, so the ingest refuses at once, before any server starts,
    /// naming language, file and markers.
    #[tokio::test]
    async fn file_outside_every_declared_project_root_refuses_before_any_server_starts() {
        let dir = repo_with(&[("lib.rs", "pub fn f() -> i32 {\n    1\n}\n")]);
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/no-project", "main").unwrap();
        let storage = store().await;
        let (blobs, _bd) = blob_store();
        let markers = vec!["Cargo.toml".to_owned(), "rust-project.json".to_owned()];
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_language_servers(
                Script::Ready
                    .rust()
                    .with_root_markers([("Rust".to_owned(), markers.clone())])
                    .with_session_bounds(session_bounds(std::time::Duration::from_secs(60)))
                    .with_session_pool_policy(warm(std::time::Duration::from_secs(60))),
            );
        let started = std::time::Instant::now();
        let error = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("a file outside every project refuses");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "the layout refusal waited {:?}",
            started.elapsed()
        );
        let IngestError::LanguageServerSession(LanguageServerSessionError::LayoutUnserved(
            crate::unparseable::UnservedLayout {
                language,
                files,
                root_markers,
                committed_tree_only,
            },
        )) = &error
        else {
            panic!("expected a LayoutUnserved refusal, got {error:?}");
        };
        assert_eq!(
            (language.as_str(), files, root_markers),
            ("rust", &vec![Utf8PathBuf::from("lib.rs")], &markers)
        );
        assert!(
            !committed_tree_only,
            "a directory ingest must not report a committed tree"
        );
        let text = error.to_string();
        for needle in [
            "`rust`",
            "lib.rs",
            "Cargo.toml",
            "rust-project.json",
            "Ready to paste: --ignore 'lib.rs'",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in {text}");
        }
        assert_eq!(pl.session_pool.starts(), 0);
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "a refused ingest recorded the artifact"
        );
    }

    /// A walk that finds a format Hylla cannot parse, code in an undeclared
    /// language AND code no server could load
    /// refuses ONCE, naming all three
    /// and one ignore list that leaves every file out, so fixing one refusal
    /// never reveals the next.
    #[tokio::test]
    async fn every_refusal_a_walk_finds_is_reported_in_one_pass() {
        let dir = repo_with(&[
            ("book.epub", ""),
            (
                "native/util.go",
                "package native\n\nfunc F() int { return 1 }\n",
            ),
            ("tools/y.rs", "pub fn y() -> i32 {\n    1\n}\n"),
        ]);
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/one-pass", "main").unwrap();
        let storage = store().await;
        let (blobs, _bd) = blob_store();
        let markers = vec!["Cargo.toml".to_owned()];
        // Go is left undeclared here, so its file is the undeclared-language leg.
        let mut requirements = shipped_requirements();
        requirements.remove("go");
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(
                Script::Ready
                    .rust()
                    .with_language_requirements(requirements)
                    .with_root_markers([("rust".to_owned(), markers)])
                    .with_session_bounds(session_bounds(std::time::Duration::from_secs(60)))
                    .with_session_pool_policy(warm(std::time::Duration::from_secs(60))),
            );
        let error = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("three refusals");
        let IngestError::Refused(refused) = &error else {
            panic!("expected every refusal at once, got {error:?}");
        };
        assert!(refused.unparseable.is_some(), "{refused:?}");
        assert!(refused.unsupported_language.is_some(), "{refused:?}");
        assert_eq!(refused.unserved.len(), 1, "{refused:?}");
        assert_eq!(
            refused.ignore,
            ["*.epub", "*.go", "tools/y.rs"],
            "one list leaves every refused file out"
        );
        let text = error.to_string();
        assert!(
            text.ends_with(
                "Ready to paste: --ignore '*.epub' --ignore '*.go' --ignore 'tools/y.rs'"
            ),
            "{text}"
        );
        assert_eq!(pl.session_pool.starts(), 0);
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "a refused ingest recorded the artifact"
        );
    }

    /// Under a declared zero idle lifetime, sessions close at the end of the
    /// ingest even when it fails after they became ready.
    #[tokio::test(flavor = "multi_thread")]
    async fn ready_session_is_closed_when_the_ingest_fails_after_it_opened() {
        let (_dir, root) = rust_repo();
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/closed-on-error", "main").unwrap();
        let (blobs, _bd) = blob_store();
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(store().await, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                loading_server(std::time::Duration::ZERO, "")
                    .in_workspace_root(workspace)
                    .with_session_bounds(session_bounds(std::time::Duration::from_secs(30)))
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            );
        let error = pl
            .ingest(&root, artifact, Snapshot::committed(1).unwrap())
            .await
            .expect_err("vectorless eligible content refuses after sessions open");
        assert!(
            matches!(error, IngestError::MissingEmbeddingDeclaration { .. }),
            "{error:?}"
        );
        let spawned = pl.session_pool.spawned();
        assert_eq!(spawned.len(), 1);
        assert!(
            !alive(spawned[0].0),
            "the server outlived the failed ingest"
        );
    }

    /// Waits until the pipeline's server start has ended, ten seconds at
    /// most: a guard against a hang, not a time the test asserts.
    async fn until_started(mut ended: tokio::sync::watch::Receiver<bool>) -> bool {
        tokio::time::timeout(
            std::time::Duration::from_secs(10),
            ended.wait_for(|ended| *ended),
        )
        .await
        .is_ok_and(|seen| seen.is_ok())
    }

    /// The scripted server, ready at once, declared whole under `policy`.
    fn scripted_at(workspace: Utf8PathBuf, policy: crate::SessionPoolPolicy) -> LanguageServers {
        loading_server(std::time::Duration::ZERO, "")
            .in_workspace_root(workspace)
            .with_session_bounds(session_bounds(std::time::Duration::from_secs(30)))
            .with_session_pool_policy(policy)
    }

    /// The in-memory peer, ready at once, declared whole for a single ingest.
    fn peer_at(workspace: Utf8PathBuf) -> LanguageServers {
        Script::Ready
            .rust()
            .in_workspace_root(workspace)
            .with_session_bounds(session_bounds(std::time::Duration::from_secs(30)))
            .with_session_pool_policy(warm(std::time::Duration::ZERO))
    }

    /// The servers start while the parse still runs: the parse's end waits
    /// for a server to have started, which a start held back behind the parse
    /// could never give it.
    #[tokio::test(flavor = "multi_thread")]
    async fn servers_start_before_parse_ends() {
        let (_dir, root) = rust_repo();
        let (_ws, workspace) = workspace_base();
        let pool = crate::LspSessionPool::new();
        let (blobs, _bd) = blob_store();
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(store().await, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_language_servers(scripted_at(workspace, warm(std::time::Duration::ZERO)))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_session_pool(pool.clone());
        let seen = Arc::new(AtomicBool::new(false));
        let (watched, seen_by) = (pl.server_start_ended.subscribe(), Arc::clone(&seen));
        pl.arm_test_injection(
            TestInjectAt::ParseEnded,
            Box::new(move || {
                Box::pin(async move {
                    seen_by.store(until_started(watched).await, Ordering::SeqCst);
                })
            }),
        );
        let artifact = ArtifactRef::new("github.com/me/start-early", "main").unwrap();
        let error = pl
            .ingest(&root, artifact, Snapshot::committed(1).unwrap())
            .await
            .expect_err("vectorless eligible content refuses after sessions open");
        assert!(
            matches!(error, IngestError::MissingEmbeddingDeclaration { .. }),
            "{error:?}"
        );
        assert!(pl.test_injection_fired(), "the parse never ended");
        assert!(
            seen.load(Ordering::SeqCst),
            "no server started while the parse ran"
        );
        assert!(pool.spawned().iter().all(|(pid, _)| !alive(*pid)));
    }

    /// Every way an ingest fails once its servers have begun to start.
    /// `plan_of` has no case: it reads only kinds the parse already took, or
    /// kinds that need no read, so after a whole parse it cannot fail.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum AfterStart {
        ReadCheckpoint,
        ReadCheckpointBase,
        StructuralOnlyOverEmbedded,
        Parse,
        Gate,
        Cancelled,
        TraceOpen,
    }

    const AFTER_START: [AfterStart; 7] = [
        AfterStart::ReadCheckpoint,
        AfterStart::ReadCheckpointBase,
        AfterStart::StructuralOnlyOverEmbedded,
        AfterStart::Parse,
        AfterStart::Gate,
        AfterStart::Cancelled,
        AfterStart::TraceOpen,
    ];

    impl AfterStart {
        fn reported(self, error: &IngestError<<PdfiumDocLoader as DocLoader>::Error>) -> bool {
            match self {
                Self::ReadCheckpoint => matches!(error, IngestError::ReadCheckpoint(_)),
                Self::ReadCheckpointBase => matches!(error, IngestError::ReadCheckpointBase(_)),
                Self::StructuralOnlyOverEmbedded => {
                    matches!(error, IngestError::StructuralOnlyOverEmbedded { .. })
                }
                Self::Parse => matches!(error, IngestError::Build(_)),
                Self::Gate => matches!(error, IngestError::PlanRefused(_)),
                Self::Cancelled => matches!(error, IngestError::CancelledAfterReconcile { .. }),
                Self::TraceOpen => matches!(error, IngestError::RequestTrace(_)),
            }
        }
    }

    struct RefusingGate;

    impl PlanGate for RefusingGate {
        fn check(&self, _plan: &crate::IngestPlan) -> Result<(), PlanRefusal> {
            Err("the plan is refused".into())
        }
    }

    /// A store whose read named by `fails` refuses, so an ingest meets that
    /// failure with its servers already starting. Everything else is the real
    /// store's.
    struct FailingReads {
        inner: SqliteStorage,
        fails: AfterStart,
    }

    impl FailingReads {
        fn refused() -> StorageError {
            StorageError::IngestCheckpointUnsupported
        }
    }

    #[async_trait::async_trait]
    impl Storage for FailingReads {
        async fn ensure_schema(&self) -> Result<(), StorageError> {
            Storage::ensure_schema(&self.inner).await
        }
        async fn upsert_artifact(
            &self,
            r: &ArtifactRef,
            m: &hylla_storage::ArtifactMeta,
        ) -> Result<(), StorageError> {
            Storage::upsert_artifact(&self.inner, r, m).await
        }
        async fn get_artifact(
            &self,
            r: &ArtifactRef,
        ) -> Result<hylla_storage::ArtifactMeta, StorageError> {
            Storage::get_artifact(&self.inner, r).await
        }
        async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), StorageError> {
            Storage::delete_artifact(&self.inner, r).await
        }
        async fn list_artifacts(
            &self,
        ) -> Result<Vec<(ArtifactRef, hylla_storage::ArtifactMeta)>, StorageError> {
            Storage::list_artifacts(&self.inner).await
        }
        async fn record_snapshot_version(
            &self,
            r: &ArtifactRef,
            mapping: &SnapshotVersion,
        ) -> Result<(), StorageError> {
            Storage::record_snapshot_version(&self.inner, r, mapping).await
        }
        async fn snapshot_versions(
            &self,
            r: &ArtifactRef,
        ) -> Result<Vec<SnapshotVersion>, StorageError> {
            Storage::snapshot_versions(&self.inner, r).await
        }
        async fn apply(&self, cs: ChangeSet) -> Result<hylla_model::ApplyReport, StorageError> {
            Storage::apply(&self.inner, cs).await
        }
        async fn apply_cas(
            &self,
            cs: ChangeSet,
            expect: hylla_storage::CasExpectation,
        ) -> Result<hylla_model::ApplyReport, StorageError> {
            Storage::apply_cas(&self.inner, cs, expect).await
        }
        async fn get_node(&self, scope: &Scope, id: &NodeId) -> Result<Node, StorageError> {
            Storage::get_node(&self.inner, scope, id).await
        }
        fn nodes(
            &self,
            q: NodeQuery,
        ) -> futures::stream::BoxStream<'_, Result<Node, StorageError>> {
            if self.fails == AfterStart::ReadCheckpointBase {
                return Box::pin(futures::stream::once(async { Err(Self::refused()) }));
            }
            Storage::nodes(&self.inner, q)
        }
        async fn nodes_page(
            &self,
            q: NodeQuery,
            limit: NonZeroU32,
            after: Option<hylla_model::Cursor>,
        ) -> Result<hylla_model::Page<Node>, StorageError> {
            Storage::nodes_page(&self.inner, q, limit, after).await
        }
        fn edges(
            &self,
            q: EdgeQuery,
        ) -> futures::stream::BoxStream<'_, Result<Edge, StorageError>> {
            Storage::edges(&self.inner, q)
        }
        async fn edges_page(
            &self,
            q: EdgeQuery,
            limit: NonZeroU32,
            after: Option<hylla_model::Cursor>,
        ) -> Result<hylla_model::Page<Edge>, StorageError> {
            Storage::edges_page(&self.inner, q, limit, after).await
        }
        async fn dep_drift(
            &self,
            r: &ArtifactRef,
        ) -> Result<Vec<hylla_model::DriftFinding>, StorageError> {
            Storage::dep_drift(&self.inner, r).await
        }
        async fn graph_head(
            &self,
            scope: Option<Scope>,
        ) -> Result<hylla_storage::GraphHead, StorageError> {
            Storage::graph_head(&self.inner, scope).await
        }
        async fn search(
            &self,
            q: hylla_model::SearchQuery,
        ) -> Result<hylla_model::Page<hylla_model::SearchHit>, StorageError> {
            Storage::search(&self.inner, q).await
        }
        fn vector(&self) -> Option<&dyn hylla_storage::VectorIndex> {
            Storage::vector(&self.inner)
        }
        async fn ingest_checkpoint(
            &self,
            r: &ArtifactRef,
        ) -> Result<Option<IngestCheckpoint>, StorageError> {
            Storage::ingest_checkpoint(&self.inner, r).await
        }
        async fn working_band_state(
            &self,
            r: &ArtifactRef,
        ) -> Result<Option<hylla_storage::WorkingBandState>, StorageError> {
            Storage::working_band_state(&self.inner, r).await
        }
        async fn artifact_mutation_epoch(&self, r: &ArtifactRef) -> Result<u64, StorageError> {
            if self.fails == AfterStart::ReadCheckpoint {
                return Err(Self::refused());
            }
            Storage::artifact_mutation_epoch(&self.inner, r).await
        }
    }

    /// Ingests a one-crate repository under `servers` and fails it as `kind`
    /// says, after its servers' start was spawned when the plan allows one.
    /// With `wait_for_spawn`, a failure the ingest is handed from outside
    /// comes once a server has started.
    async fn refused_after_start(
        kind: AfterStart,
        servers: LanguageServers,
        wait_for_spawn: bool,
    ) -> (
        IngestError<<PdfiumDocLoader as DocLoader>::Error>,
        Arc<crate::LspSessionPool>,
    ) {
        let (_dir, root) = rust_repo();
        let artifact = ArtifactRef::new("github.com/me/after-start", "main").unwrap();
        let mut version = Snapshot::committed(1).unwrap();
        let inner = embedding_store().await;
        if kind == AfterStart::StructuralOnlyOverEmbedded {
            let (blobs, _bd) = blob_store();
            embedding_pipeline(inner.clone(), blobs)
                .ingest(&root, artifact.clone(), version)
                .await
                .expect("embedded ingest");
            version = Snapshot::committed(2).unwrap();
        }
        let pool = crate::LspSessionPool::new();
        let (blobs, _bd) = blob_store();
        let mut pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(
            FailingReads { inner, fails: kind },
            None,
            blobs,
        )
        .with_language_servers(crate::testing::serverless_languages())
        .with_language_servers(servers)
        .with_embedding_units(crate::testing::shipped_embedding_units())
        .with_session_pool(pool.clone());
        match kind {
            AfterStart::Gate => pl = pl.with_plan_gate(Arc::new(RefusingGate)),
            AfterStart::StructuralOnlyOverEmbedded => pl = pl.with_structural_only(),
            _ => {}
        }
        let cancel = CancelToken::new();
        if matches!(kind, AfterStart::Parse | AfterStart::Cancelled) {
            let (watched, cancelled, file) = (
                pl.server_start_ended.subscribe(),
                cancel.clone(),
                root.join("lib.rs"),
            );
            pl.arm_test_injection(
                TestInjectAt::BesideServerStart,
                Box::new(move || {
                    Box::pin(async move {
                        if wait_for_spawn {
                            until_started(watched).await;
                        }
                        if kind == AfterStart::Cancelled {
                            cancelled.cancel();
                        } else {
                            std::fs::remove_file(&file).expect("remove the file the parse reads");
                        }
                    })
                }),
            );
        }
        let evidence = TempDir::new().expect("evidence");
        let declaration = (kind == AfterStart::TraceOpen).then(|| {
            let path = utf8_root(&evidence).join("trace.jsonl");
            std::fs::write(&path, b"retained evidence").expect("existing evidence");
            crate::lsp::trace::TraceDeclaration {
                path,
                capacity: std::num::NonZeroUsize::new(64).expect("positive capacity"),
            }
        });
        let error = pl
            .ingest_inner(
                &root,
                artifact,
                version,
                IngestRunOptions {
                    cancel: &cancel,
                    concurrency: default_concurrency(),
                    publication_mapping: None,
                    operation_identity: None,
                    request_trace: declaration.as_ref(),
                },
            )
            .await
            .expect_err("the ingest fails after its start");
        (error, pool)
    }

    /// A failure after the start leaves no server running and no key held
    /// under a zero idle lifetime, whichever step failed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refusal_after_start_leaves_no_server_at_zero_idle() {
        for kind in AFTER_START {
            let (_ws, workspace) = workspace_base();
            let (error, pool) = refused_after_start(
                kind,
                scripted_at(workspace, warm(std::time::Duration::ZERO)),
                true,
            )
            .await;
            assert!(kind.reported(&error), "{kind:?}: {error:?}");
            let spawned = pool.spawned();
            assert_eq!(
                spawned.len(),
                1,
                "{kind:?}: the server did not start beside the ingest"
            );
            assert!(
                spawned.iter().all(|(pid, _)| !alive(*pid)),
                "{kind:?}: a server outlived the failed ingest"
            );
            assert_eq!(
                pool.warm(),
                Vec::new(),
                "{kind:?}: the pool still holds a key"
            );
        }
    }

    /// A cancel or an error after the start hands the started server back to
    /// the pool: kept warm for the next ingest, its key free, never thrown
    /// away and never left behind.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refusal_after_start_hands_its_warm_server_back_to_the_pool() {
        for kind in AFTER_START {
            let (_ws, workspace) = workspace_base();
            let (error, pool) = refused_after_start(
                kind,
                scripted_at(workspace, warm(std::time::Duration::from_secs(60))),
                true,
            )
            .await;
            assert!(kind.reported(&error), "{kind:?}: {error:?}");
            let spawned: Vec<u32> = pool.spawned().iter().map(|(pid, _)| *pid).collect();
            let held = pool.warm();
            assert_eq!(held.len(), 1, "{kind:?}: {held:?}");
            assert!(!held[0].serving, "{kind:?}: the key is still busy");
            assert_eq!(
                held[0].pids, spawned,
                "{kind:?}: the warm server was not kept"
            );
            assert!(spawned.iter().all(|pid| alive(*pid)), "{kind:?}");
            assert!(pool.close_root(&held[0].key.source_root).await.is_empty());
            assert!(
                spawned.iter().all(|pid| !alive(*pid)),
                "{kind:?}: closing the project left a server"
            );
            assert_eq!(pool.warm(), Vec::new(), "{kind:?}");
        }
    }

    /// The server that cannot start beside a failing ingest never hides the
    /// failure: the step that failed is reported, and nothing is left running.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_refusal_and_a_spawn_failure_report_the_refusal() {
        let failing = |workspace: Utf8PathBuf| {
            server("false", &[])
                .in_workspace_root(workspace)
                .with_session_bounds(session_bounds(std::time::Duration::from_secs(30)))
                .with_session_pool_policy(warm(std::time::Duration::ZERO))
        };
        let (_dir, root) = rust_repo();
        let (_ws, workspace) = workspace_base();
        let (blobs, _bd) = blob_store();
        let alone = IngestPipeline::<_, PdfiumDocLoader, _>::new(store().await, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_language_servers(failing(workspace))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &root,
                ArtifactRef::new("github.com/me/start-fails", "main").unwrap(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect_err("a server that exits at once cannot start");
        assert!(
            matches!(alone, IngestError::LanguageServerSession(_)),
            "the control: {alone:?}"
        );
        for kind in AFTER_START {
            let (_ws, workspace) = workspace_base();
            let (error, pool) = refused_after_start(kind, failing(workspace), false).await;
            assert!(kind.reported(&error), "{kind:?}: {error:?}");
            assert!(
                pool.spawned().iter().all(|(pid, _)| !alive(*pid)),
                "{kind:?}: a server outlived the failed ingest"
            );
            assert_eq!(pool.warm(), Vec::new(), "{kind:?}");
        }
    }

    /// A plan refused at the walk is reported after the reads, the parse and
    /// the gate, ahead of the documents and the trace file. It starts no
    /// server.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_plan_refusal_is_reported_after_the_parse_and_the_gate() {
        for kind in AFTER_START {
            let (_ws, workspace) = workspace_base();
            let unbounded = Script::Ready
                .rust()
                .in_workspace_root(workspace)
                .with_session_pool_policy(warm(std::time::Duration::ZERO));
            let (error, pool) = refused_after_start(kind, unbounded, false).await;
            let plan_refused = matches!(
                &error,
                IngestError::LanguageServerSession(
                    LanguageServerSessionError::BoundsUndeclared { .. }
                )
            );
            if kind == AfterStart::TraceOpen {
                assert!(plan_refused, "{kind:?}: {error:?}");
            } else {
                assert!(kind.reported(&error), "{kind:?}: {error:?}");
            }
            // A peer has no PID. The pool counts attempts before it picks a transport.
            assert_eq!(
                pool.starts(),
                0,
                "{kind:?}: a refused plan attempted a start"
            );
            assert!(
                pool.spawned().is_empty(),
                "{kind:?}: a refused plan started a server"
            );
        }
    }

    /// The start's handshake reaches the request trace although the start
    /// began before the trace file was made.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_request_trace_keeps_its_lsp_start_lines() {
        let (_dir, root) = rust_repo();
        let (_ws, workspace) = workspace_base();
        let evidence = TempDir::new().expect("evidence");
        let path = utf8_root(&evidence).join("trace.jsonl");
        let declaration = crate::lsp::trace::TraceDeclaration {
            path: path.clone(),
            capacity: std::num::NonZeroUsize::new(64).expect("positive capacity"),
        };
        let (blobs, _bd) = blob_store();
        let error = IngestPipeline::<_, PdfiumDocLoader, _>::new(store().await, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_language_servers(peer_at(workspace))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest_with_publication_and_trace(
                &root,
                ArtifactRef::new("github.com/me/start-traced", "main").unwrap(),
                Snapshot::committed(1).unwrap(),
                None,
                Some(&declaration),
            )
            .await
            .expect_err("vectorless eligible content refuses after sessions open");
        assert!(
            matches!(error, IngestError::MissingEmbeddingDeclaration { .. }),
            "{error:?}"
        );
        let started: Vec<(String, String)> = std::fs::read_to_string(&path)
            .expect("trace")
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("JSONL"))
            .filter(|line| line["phase"] == "lsp.start")
            .map(|line| {
                (
                    line["method"].as_str().unwrap_or_default().to_owned(),
                    line["hop"].as_str().unwrap_or_default().to_owned(),
                )
            })
            .collect();
        for hop in ["send", "reply"] {
            assert!(
                started.contains(&("initialize".to_owned(), hop.to_owned())),
                "no initialize {hop} under lsp.start: {started:?}"
            );
        }
    }

    /// The lines one scripted start records while no trace is attached.
    async fn scripted_start_handshake() -> Vec<RequestTraceEvent> {
        let (_dir, root) = rust_repo();
        let (_ws, workspace) = workspace_base();
        let (blobs, _bd) = blob_store();
        let pl = IngestPipeline::<_, PdfiumDocLoader, _>::new(store().await, None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_language_servers(peer_at(workspace))
            .with_embedding_units(crate::testing::shipped_embedding_units());
        let artifact = ArtifactRef::new("github.com/me/held-burst", "main").unwrap();
        let source = Arc::new(SourceTree::open(&root, &artifact.branch).expect("source"));
        let walked =
            walker::walk_source_declared(&source, &SkipList::shipped(), &CallIgnore::none())
                .expect("walk")
                .files;
        let ServerPlan {
            detected,
            projects,
            session,
        } = pl
            .server_plan(&root, &artifact, &walked, &source)
            .expect("plan");
        let deferred = Arc::new(DeferredTrace::default());
        let lease = ServerStart::spawn(
            &artifact,
            ServerStartPlan {
                pool: Arc::clone(&pl.session_pool),
                session: session.expect("a server session"),
                source,
                detected,
                projects,
                trace: Some(Arc::clone(&deferred) as Arc<dyn RequestTraceSink>),
                ended: pl.server_start_ended.clone(),
            },
        )
        .join(&Timings::default(), &artifact)
        .await
        .expect("the scripted server starts");
        warn_close_failures(lease.release().await);
        let handshake = match &*deferred.0.lock().expect("held lines") {
            Deferred::Held(held) => held.clone(),
            Deferred::Passed(_) => panic!("no trace was attached"),
        };
        assert!(!handshake.is_empty(), "the start traced nothing");
        handshake
    }

    /// A start line recorded just after the held lines were replayed is not
    /// lost to a channel the replay left full: the switch to passing lines
    /// straight on waits until the channel has room again.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_first_start_line_after_the_replay_waits_for_room() {
        let handshake = scripted_start_handshake().await;
        let [first, later, ..] = handshake.as_slice() else {
            panic!("the start traced fewer than two lines: {handshake:?}");
        };
        let (trace, mut tap) = crate::lsp::trace::RunTrace::held_open(1);
        let deferred = DeferredTrace::default();
        deferred.record(first);
        let mut attach = std::pin::pin!(deferred.attach(&trace));
        assert!(
            futures::poll!(attach.as_mut()).is_pending(),
            "the replay filled the channel, so the switch must wait for room"
        );
        deferred.record(later);
        let ((), seen) = tokio::join!(attach, async { [tap.next().await, tap.next().await] });
        deferred.record(later);
        let after = tap.next().await;
        trace.check().expect("the line after the switch found room");
        let key = |event: &RequestTraceEvent| Some((event.method.clone(), event.request_id));
        assert_eq!(seen, [key(first), key(later)]);
        assert_eq!(after, key(later));
    }

    /// Lines a start recorded before the trace file opened all reach it, in
    /// order, though they are many more than the trace's channel holds at
    /// once.
    #[tokio::test(flavor = "multi_thread")]
    async fn held_start_lines_all_reach_a_trace_smaller_than_their_burst() {
        let handshake = scripted_start_handshake().await;
        let deferred = DeferredTrace::default();
        for _ in 0..64 {
            for event in &handshake {
                deferred.record(event);
            }
        }
        let evidence = TempDir::new().expect("evidence");
        let path = utf8_root(&evidence).join("trace.jsonl");
        let mut trace =
            crate::lsp::trace::RunTrace::open(Some(&crate::lsp::trace::TraceDeclaration {
                path: path.clone(),
                capacity: std::num::NonZeroUsize::MIN,
            }))
            .expect("trace");
        deferred.attach(&trace).await;
        trace
            .finish()
            .await
            .expect("every held line reaches the file");
        let written: Vec<(String, String, Option<u64>)> = std::fs::read_to_string(&path)
            .expect("trace")
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).expect("JSONL"))
            .map(|line| {
                (
                    line["phase"].as_str().unwrap_or_default().to_owned(),
                    line["method"].as_str().unwrap_or_default().to_owned(),
                    line["request_id"].as_u64(),
                )
            })
            .collect();
        let held: Vec<(String, String, Option<u64>)> = std::iter::repeat_n(&handshake, 64)
            .flatten()
            .map(|event| {
                (
                    "lsp.start".to_owned(),
                    event.method.clone(),
                    event.request_id,
                )
            })
            .collect();
        assert_eq!(written, held);
    }

    // The readiness gate asks first at a use of a name `shapes` declares, which
    // `mod shapes;` lets it trace to `src/shapes.rs`, and at `drain`'s use of
    // `take` after it. rust-analyzer's own ready signal must hold as well, so
    // the gate does not open on the in-crate answer alone.
    const CALLS_LIB: &str = "mod shapes;\n\nuse shapes::{Shape, Square, area_sum};\n\
        use std::mem::take;\n\n\
        pub fn drain(values: &mut Vec<f64>) -> Vec<f64> {\n    take(values)\n}\n\n\
        pub fn total_area(side: f64) -> f64 {\n    let square = Square { side };\n    \
        describe(&square) + area_sum(&[side])\n}\n\n\
        pub fn describe(shape: &dyn Shape) -> f64 {\n    shape.area()\n}\n\n\
        pub fn trimmed_len(text: &str) -> usize {\n    text.trim().len()\n}\n";
    const CALLS_SHAPES: &str = "pub trait Shape {\n    fn area(&self) -> f64;\n}\n\n\
        pub struct Square {\n    pub side: f64,\n}\n\n\
        impl Shape for Square {\n    fn area(&self) -> f64 {\n        self.side * self.side\n    }\n}\n\n\
        pub fn area_sum(sides: &[f64]) -> f64 {\n    sides.iter().map(|side| side * side).sum()\n}\n";

    /// A crate whose `src/lib.rs` uses `assist`, which `src/helpers.rs`
    /// declares, so the readiness gate asks at that use and waits for an
    /// answer in another file. With `wired` false, `lib.rs` has no
    /// `mod helpers;`: the import names a module the crate does not have, so
    /// the real server, however loaded, never answers outside `lib.rs`.
    fn helpers_crate(wired: bool) -> (TempDir, Utf8PathBuf) {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        std::fs::create_dir(root.join("src")).expect("src dir");
        let module = if wired { "mod helpers;\n" } else { "" };
        for (path, body) in [
            (
                "Cargo.toml",
                "[package]\nname = \"gated\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"
                    .to_owned(),
            ),
            (
                "src/lib.rs",
                format!(
                    "{module}use crate::helpers::assist;\n\npub fn f() -> i32 {{\n    assist(1)\n}}\n"
                ),
            ),
            (
                "src/helpers.rs",
                "pub fn assist(n: i32) -> i32 {\n    n + 1\n}\n".to_owned(),
            ),
        ] {
            std::fs::write(root.join(path), body).expect("write fixture");
        }
        (dir, root)
    }

    /// Ingests `root` with the real rust-analyzer under a declared ready
    /// deadline, declared session-wide and as the shipped server's own, which
    /// is the one its session runs under; returns the store so a caller can
    /// read what was published.
    async fn ingest_on_rust_analyzer(
        root: &Utf8Path,
        artifact: &ArtifactRef,
        ready_deadline: std::time::Duration,
    ) -> (
        SqliteStorage,
        Result<IngestReport, IngestError<<PdfiumDocLoader as DocLoader>::Error>>,
    ) {
        let (_ws, workspace) = workspace_base();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let mut bounds = session_bounds(std::time::Duration::from_secs(60));
        bounds.ready_deadline = ready_deadline;
        let outcome = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                rust_analyzer_declared(|candidate| crate::lsp::detect::ServerCandidate {
                    query_bounds: candidate.query_bounds.map(|own| {
                        crate::lsp::detect::QueryBounds {
                            ready_deadline: Some(ready_deadline),
                            ..own
                        }
                    }),
                    ..candidate
                })
                .in_workspace_root(workspace)
                .with_session_bounds(bounds)
                .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .ingest(root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await;
        (storage, outcome)
    }

    /// The timings name the warm-up and the calls phase whether the calls
    /// pass succeeds or fails: one server ends its load and answers, the other
    /// never ends it and is refused by the declared ready deadline. The load
    /// starts at the first document the warm-up opens, so the warm-up always
    /// waits for it.
    #[tokio::test(flavor = "multi_thread")]
    async fn server_timing_covers_success_and_a_failed_calls_phase() {
        let deadline = std::time::Duration::from_millis(300);
        for ready in [false, true] {
            let dir = TempDir::new().expect("tempdir");
            let root = utf8_root(&dir);
            std::fs::write(root.join("lib.rs"), LOADING_LIB).expect("write fixture");
            let load = if ready {
                std::time::Duration::from_millis(20)
            } else {
                std::time::Duration::from_secs(3600)
            };
            let servers = scripted_server(
                &[
                    [load.as_millis().to_string(), String::new()].as_slice(),
                    &crate::testing::load_on("textDocument/didOpen"),
                ]
                .concat(),
                quiescent_signal,
            );
            let artifact = ArtifactRef::new("github.com/me/failed-calls-timing", "main").unwrap();
            let (_ws, workspace) = workspace_base();
            let storage = vector_store(crate::testing::dimension()).await;
            let (blobs, _bd) = blob_store();
            let mut bounds = session_bounds(std::time::Duration::from_secs(30));
            bounds.ready_deadline = if ready {
                std::time::Duration::from_secs(120)
            } else {
                deadline
            };
            let pipeline =
                IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
                    .with_content_embedding(crate::testing::content_embedding_runtime())
                    .with_embedding_units(crate::testing::shipped_embedding_units())
                    .with_language_servers(
                        servers
                            .in_workspace_root(workspace)
                            .with_session_bounds(bounds)
                            .with_session_pool_policy(warm(std::time::Duration::ZERO)),
                    );
            let timings = Timings::default();
            let cancel = CancelToken::new();
            let mut lease = None;
            let mut trace = crate::lsp::trace::RunTrace::open(None).expect("trace disabled");
            let outcome = pipeline
                .ingest_in_sessions(
                    &root,
                    artifact.clone(),
                    Snapshot::committed(1).unwrap(),
                    IngestRunOptions {
                        cancel: &cancel,
                        concurrency: 1,
                        publication_mapping: None,
                        operation_identity: None,
                        request_trace: None,
                    },
                    &mut lease,
                    &mut LeftOut::default(),
                    &timings,
                    &mut trace,
                )
                .await;
            if let Some(lease) = lease {
                warn_close_failures(lease.release().await);
            }
            let summary = timings.summary();
            if ready {
                outcome.expect("the server ends its load and answers");
                assert!(summary.lsp_warmup_ms > 0, "{summary:?}");
                // The questions are proven asked by the edge their answers
                // made, never by their time: once the server has loaded, they
                // can all be answered inside one millisecond.
                assert_eq!(
                    call_edges(&storage, &artifact).await,
                    [("caller".to_owned(), "callee".to_owned())],
                    "{summary:?}"
                );
                assert!(Storage::get_artifact(&storage, &artifact).await.is_ok());
            } else {
                assert!(
                    matches!(outcome, Err(IngestError::CallEdges(_))),
                    "{outcome:?}"
                );
                assert!(
                    u128::from(summary.lsp_warmup_ms) >= deadline.as_millis(),
                    "{summary:?}"
                );
                assert_untouched(&storage, &artifact).await;
            }
            assert!(
                summary
                    .phases
                    .iter()
                    .any(|(phase, _)| *phase == "lsp.calls"),
                "{summary:?}"
            );
        }
    }

    /// The real server whose gate can never open refuses by the declared
    /// deadline: the ingest names the server, the file and the bound, and
    /// nothing is published. The gate is held shut by the fixture, never by
    /// racing the server's load against a short deadline, because a fast
    /// machine loads rust-analyzer inside any deadline short enough to test.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_real_server_not_ready_by_the_declared_deadline_refuses_the_ingest() {
        let (_dir, root) = helpers_crate(false);
        let artifact = ArtifactRef::new("github.com/me/unready", "main").unwrap();
        let started = std::time::Instant::now();
        let (storage, outcome) =
            ingest_on_rust_analyzer(&root, &artifact, std::time::Duration::from_millis(1500)).await;
        let error = outcome.expect_err("the gate never opens");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(60),
            "a 1.5 s declared ready deadline took {:?}",
            started.elapsed()
        );
        let IngestError::CallEdges(CallEdgeError::TimedOut(timed)) = &error else {
            panic!("expected a call-edge time-bound refusal, got {error:?}");
        };
        assert_eq!(
            (
                timed.language.as_str(),
                timed.command.as_str(),
                timed.path.as_str()
            ),
            ("rust", "rust-analyzer", "src/lib.rs")
        );
        // Which half of the gate ran out first, and so whether the places
        // asked at are named, depends on how fast the real server loads; the
        // scripted-server tests pin the places text.
        assert!(
            timed.request.starts_with("the readiness probe"),
            "{}",
            timed.request
        );
        assert_eq!(
            (timed.bound, timed.after),
            ("ready_deadline_ms", std::time::Duration::from_millis(1500))
        );
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "a refused ingest published the artifact"
        );
    }

    /// The control for the refusal above: the same crate with its module
    /// declared opens the same gate on the real server, so the refusal comes
    /// from the unanswerable probe and not from the fixture or the server.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_real_server_ready_by_the_declared_deadline_ingests_the_same_crate() {
        let (_dir, root) = helpers_crate(true);
        let artifact = ArtifactRef::new("github.com/me/ready", "main").unwrap();
        let (storage, outcome) =
            ingest_on_rust_analyzer(&root, &artifact, std::time::Duration::from_secs(120)).await;
        outcome.expect("a loaded server answers at the use in another file");
        assert!(
            Storage::get_artifact(&storage, &artifact).await.is_ok(),
            "a ready ingest did not publish the artifact"
        );
    }

    /// The scripted server declared as the rust server, loading for `load`,
    /// never answering `mute`, and declaring the status notification it
    /// reports the end of its load with.
    fn loading_server(load: std::time::Duration, mute: &str) -> LanguageServers {
        loading_server_declared(load, mute, quiescent_signal)
    }

    /// The scripted server declared as the rust server with whatever status
    /// declaration `declare` adds to its bare candidate.
    fn loading_server_declared(
        load: std::time::Duration,
        mute: &str,
        declare: impl FnOnce(crate::lsp::detect::ServerCandidate) -> crate::lsp::detect::ServerCandidate,
    ) -> LanguageServers {
        scripted_server(&[load.as_millis().to_string(), mute.to_owned()], declare)
    }

    /// The shape rust-analyzer gave under load: the server reloads its
    /// workspace in the middle of the call pass, says so (not quiescent), and
    /// meanwhile answers a declaration's own name with NO call-hierarchy item —
    /// a success, not a refusal. Taken as an answer, the unit is never asked
    /// for its calls and its edges vanish from the graph. No answer given while
    /// the server's declared signal was withdrawn is taken: the question is
    /// asked again once the server is ready, so the edge is there.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_empty_call_hierarchy_item_from_a_reloading_server_is_asked_again() {
        let artifact = ArtifactRef::new("github.com/me/reloading", "main").unwrap();
        let servers = scripted_server(
            &["0".to_owned(), String::new(), "1500".to_owned()],
            quiescent_signal,
        );
        let (storage, outcome) = ingest_with_loading_server(
            servers,
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
        )
        .await;
        let report = outcome.expect("ingest");
        assert_eq!(
            call_edges(&storage, &artifact).await,
            [("caller".to_owned(), "callee".to_owned())],
            "the edge was dropped on the reloading server's empty answer"
        );
        assert!(report.call_hierarchy_gaps.is_empty(), "{report:?}");
    }

    /// A declaration a READY server places no callable at — code its build
    /// configuration leaves out, measured on rust-analyzer — gets no edge, and
    /// the report names it rather than reading it as calling nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_declaration_a_ready_server_places_no_callable_at_is_named() {
        let artifact = ArtifactRef::new("github.com/me/unplaced", "main").unwrap();
        // The server finds `fn name(` only, so a space before the paren hides
        // the declaration from it, as a disabled `cfg` hides one from
        // rust-analyzer.
        let lib = format!("{LOADING_LIB}\npub fn hidden () -> i32 {{\n    2\n}}\n");
        let (storage, outcome) = ingest_lib_with_server(
            &lib,
            Script::Ready.rust(),
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
        )
        .await;
        let report = outcome.expect("ingest");
        let gaps: Vec<&str> = report
            .call_hierarchy_gaps
            .iter()
            .map(|gap| gap.node_id.as_str())
            .collect();
        assert_eq!(gaps.len(), 1, "{gaps:?}");
        assert!(gaps[0].ends_with("/hidden"), "{gaps:?}");
        assert_eq!(
            call_edges(&storage, &artifact).await,
            [("caller".to_owned(), "callee".to_owned())]
        );
    }

    /// A declaration the ready server placed no callable at is stored by its
    /// declaration's file.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_call_hierarchy_gap_stores_its_declarations_file_as_a_gap_file() {
        let artifact = ArtifactRef::new("github.com/me/gap-file-call", "main").unwrap();
        let lib = format!("{LOADING_LIB}\npub fn hidden () -> i32 {{\n    2\n}}\n");
        let (storage, outcome) = ingest_fixture_with_server(
            &[("lib.rs", &lib)],
            Script::Ready.rust(),
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
            true,
        )
        .await;
        let report = outcome.expect("ingest");
        assert_eq!(report.call_hierarchy_gaps.len(), 1, "{report:?}");
        assert!(report.unresolved_imports.is_empty(), "{report:?}");
        assert_eq!(
            stored_gap_files(&storage, &artifact).await,
            Some(BTreeSet::from([Utf8PathBuf::from("lib.rs")]))
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unnamed_call_unit_stores_its_file_in_the_receipt() {
        let artifact = ArtifactRef::new("fixture/unnamed-gap", "main").unwrap();
        let servers = Script::Ready.servers("typescript");
        let (storage, outcome) = ingest_fixture_with_server(
            &[("bound.ts", "let l1 = () => 2;\n")],
            servers,
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
            true,
        )
        .await;
        let report = outcome.expect("ingest");
        assert!(report.call_hierarchy_gaps.is_empty(), "{report:?}");
        assert!(report.unresolved_imports.is_empty(), "{report:?}");
        assert!(report.declared_body_gaps.is_empty(), "{report:?}");
        assert!(report.re_export_gaps.is_empty(), "{report:?}");
        assert_eq!(
            stored_gap_files(&storage, &artifact).await,
            Some(BTreeSet::from([Utf8PathBuf::from("bound.ts")]))
        );
        let at = SnapshotPredicate::At(Snapshot::committed(1).unwrap());
        let start = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("bound.ts")
            .segment("l1")
            .build();
        let note = CallCoverage::new(Arc::new(storage))
            .calls_not_answered(&artifact, at, &start, |_, _| true)
            .await;
        assert!(
            matches!(
                note,
                Some(CallsNotAnswered::Gaps {
                    unnamed: 1,
                    functions: 0,
                    ..
                })
            ),
            "{note:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_unnamed_impl_block_stores_only_its_file_in_the_receipt() {
        let artifact = ArtifactRef::new("fixture/unnamed-impl", "main").unwrap();
        let (storage, outcome) = ingest_fixture_with_server(
            &[
                ("lib.rs", LOADING_LIB),
                ("body.rs", "trait SizedBody { const SIZE: usize; }\nstruct Body;\nimpl SizedBody for Body { const SIZE: usize = 1; }\n"),
            ],
            Script::Ready.rust(),
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
            true,
        )
        .await;
        let report = outcome.expect("ingest");
        assert!(report.call_hierarchy_gaps.is_empty(), "{report:?}");
        assert!(report.unresolved_imports.is_empty(), "{report:?}");
        assert!(report.declared_body_gaps.is_empty(), "{report:?}");
        assert!(report.re_export_gaps.is_empty(), "{report:?}");
        assert_eq!(
            stored_gap_files(&storage, &artifact).await,
            Some(BTreeSet::from([Utf8PathBuf::from("body.rs")]))
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_directory_ingest_leaves_artifact_gap_files_unknown() {
        let artifact = ArtifactRef::new("fixture/directory-gaps", "main").unwrap();
        let (storage, outcome) = ingest_lib_with_server(
            LOADING_LIB,
            Script::Ready.rust(),
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
        )
        .await;
        let report = outcome.expect("ingest directory");
        assert!(report.unserved_languages.is_empty(), "{report:?}");
        assert!(report.servers_without_ready_signal.is_empty(), "{report:?}");
        assert_eq!(stored_gap_files(&storage, &artifact).await, None);
    }

    #[test]
    fn recording_gap_files_requires_complete_coverage() {
        for (case, lease, signals, served, tree, implements, expected) in [
            ("complete", true, true, true, true, true, true),
            ("no server lease", false, true, true, true, true, false),
            ("no ready signal", true, false, true, true, true, false),
            ("unserved language", true, true, false, true, true, false),
            ("directory", true, true, true, false, true, false),
            (
                "language-wide implements gap",
                true,
                true,
                true,
                true,
                false,
                false,
            ),
        ] {
            assert_eq!(
                can_record_gap_files(lease, signals, served, tree, implements),
                expected,
                "{case}"
            );
        }
    }

    /// An ingest no language server served asked nothing, so it stores no
    /// record of gap files and the next ingest asks every file.
    #[tokio::test]
    async fn an_ingest_with_no_server_stores_no_gap_file_record() {
        let dir = eligible_rust_repo();
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/gap-file-serverless", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage.clone(), blobs)
            .with_structural_only()
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");
        assert!(report.unresolved_imports.is_empty(), "{report:?}");
        assert_eq!(stored_gap_files(&storage, &artifact).await, None);
    }

    /// Commits `files` on `main` on top of its head, checking them out and
    /// indexing them too.
    fn commit_next(root: &Utf8Path, files: &[(&str, &str)]) {
        let repo = gix::open(root.as_std_path()).expect("open");
        let head = repo.head_commit().expect("head");
        let mut tree: gix::objs::Tree = head.tree().expect("tree").decode().expect("decode").into();
        for (name, body) in files {
            let oid = repo.write_blob(body.as_bytes()).expect("blob").detach();
            tree.entries.retain(|e| e.filename != *name);
            tree.entries.push(gix::objs::tree::Entry {
                mode: gix::objs::tree::EntryKind::Blob.into(),
                filename: (*name).into(),
                oid,
            });
            std::fs::write(root.join(name).as_std_path(), body).expect("checkout");
        }
        tree.entries.sort();
        let tree = repo.write_object(&tree).expect("tree").detach();
        let sig = gix::actor::SignatureRef {
            name: "T".into(),
            email: "t@t.test".into(),
            time: "1700000001 +0000",
        };
        repo.commit_as(sig, sig, "HEAD", "next", tree, [head.id])
            .expect("commit");
        index_main_head(root);
    }

    /// Commits exactly `files`, whose paths may name directories, as `main`'s
    /// next head, starting the repository on the first call, and checks them
    /// out; a file the head held that `files` leaves out is removed from the
    /// checkout too, as `git rm` and a commit would. A server kept warm then follows each new head, as it does for a
    /// person's checkout; a plain directory is never reused.
    fn commit_files(root: &Utf8Path, files: &[(&str, &str)]) {
        #[derive(Default)]
        struct Dir {
            files: BTreeMap<String, gix::ObjectId>,
            dirs: BTreeMap<String, Dir>,
        }
        fn write(repo: &gix::Repository, dir: &Dir) -> gix::ObjectId {
            let mut tree = gix::objs::Tree::empty();
            for (name, oid) in &dir.files {
                tree.entries.push(gix::objs::tree::Entry {
                    mode: gix::objs::tree::EntryKind::Blob.into(),
                    filename: name.as_str().into(),
                    oid: *oid,
                });
            }
            for (name, sub) in &dir.dirs {
                tree.entries.push(gix::objs::tree::Entry {
                    mode: gix::objs::tree::EntryKind::Tree.into(),
                    filename: name.as_str().into(),
                    oid: write(repo, sub),
                });
            }
            tree.entries.sort();
            repo.write_object(&tree).expect("tree").detach()
        }
        let repo = gix::open(root.as_std_path()).unwrap_or_else(|_| {
            let repo = gix::init(root.as_std_path()).expect("gix init");
            std::fs::write(
                root.join(".git/HEAD").as_std_path(),
                "ref: refs/heads/main\n",
            )
            .expect("HEAD on main");
            repo
        });
        if let Ok(head) = repo.head_commit() {
            let kept: BTreeSet<&str> = files.iter().map(|(path, _)| *path).collect();
            let held = head
                .tree()
                .expect("tree")
                .traverse()
                .breadthfirst
                .files()
                .expect("list head");
            for entry in held.into_iter().filter(|entry| !entry.mode.is_tree()) {
                let path = entry.filepath.to_string();
                if !kept.contains(path.as_str()) {
                    std::fs::remove_file(root.join(&path).as_std_path())
                        .expect("remove from checkout");
                }
            }
        }
        let mut top = Dir::default();
        for (path, body) in files {
            let full = root.join(path);
            std::fs::create_dir_all(full.parent().expect("parent")).expect("dirs");
            std::fs::write(&full, body).expect("checkout");
            let mut parts: Vec<&str> = path.split('/').collect();
            let name = parts.pop().expect("a file name");
            let dir = parts.into_iter().fold(&mut top, |dir, part| {
                dir.dirs.entry(part.to_owned()).or_default()
            });
            dir.files.insert(
                name.to_owned(),
                repo.write_blob(body.as_bytes()).expect("blob").detach(),
            );
        }
        let tree = write(&repo, &top);
        let parent = repo.head_id().ok().map(gix::Id::detach);
        let sig = gix::actor::SignatureRef {
            name: "T".into(),
            email: "t@t.test".into(),
            time: "1700000000 +0000",
        };
        repo.commit_as(sig, sig, "HEAD", "commit", tree, parent)
            .expect("commit");
        index_main_head(root);
    }

    /// Commits the head tree less `names` onto `main`, and removes them from
    /// the checkout, as `git rm` and a commit would.
    fn commit_removing(root: &Utf8Path, names: &[&str]) {
        let repo = gix::open(root.as_std_path()).expect("open");
        let head = repo.head_commit().expect("head");
        let mut tree: gix::objs::Tree = head.tree().expect("tree").decode().expect("decode").into();
        let before = tree.entries.len();
        tree.entries
            .retain(|e| !names.iter().any(|name| e.filename == *name));
        assert_eq!(
            tree.entries.len(),
            before - names.len(),
            "every name was committed"
        );
        for name in names {
            std::fs::remove_file(root.join(name).as_std_path()).expect("remove from checkout");
        }
        let tree = repo.write_object(&tree).expect("tree").detach();
        let sig = gix::actor::SignatureRef {
            name: "T".into(),
            email: "t@t.test".into(),
            time: "1700000002 +0000",
        };
        repo.commit_as(sig, sig, "HEAD", "remove", tree, [head.id])
            .expect("commit");
        index_main_head(root);
    }

    /// A server kept warm across a commit answers from the new head:
    /// the file it had open from the first ingest is told its new
    /// bytes before anything is asked. `lib.rs` is asked first and calls into
    /// `z.rs`, which the commit changed by adding a function above the callee;
    /// a server still holding the old `z.rs` places the call on that new
    /// function. One server serves both ingests.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_warm_server_answers_from_the_new_head_not_the_file_it_held_open() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        // More units in `lib.rs` than a pass asks at once, so `caller` is
        // answered in a chunk that asks nothing about `z.rs`.
        let fillers: String = (0..12)
            .map(|i| format!("\npub fn filler_{i}() -> i32 {{\n    {i}\n}}\n"))
            .collect();
        let lib = format!("mod z;\n\npub fn caller() -> i32 {{\n    z::target()\n}}\n{fillers}");
        let lib = lib.as_str();
        commit_main(
            &root,
            &[
                ("Cargo.toml", ROOT_LIB_MANIFEST),
                ("lib.rs", lib),
                ("z.rs", "pub fn target() -> i32 {\n    1\n}\n"),
            ],
        );
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/warm-follow", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let pool = crate::LspSessionPool::new();
        let mut bounds = session_bounds(std::time::Duration::from_secs(60));
        bounds.ready_deadline = std::time::Duration::from_secs(120);
        let declared = shipped_rust_declared(|real| crate::lsp::detect::ServerCandidate {
            restart_on: real.restart_on,
            ..quiescent_signal(Script::Warm.candidate())
        })
        .in_workspace_root(workspace)
        .with_session_bounds(bounds)
        .with_session_pool_policy(warm(std::time::Duration::from_secs(60)));
        let ingest = |snapshot: i64| {
            let (storage, pool, declared) = (storage.clone(), pool.clone(), declared.clone());
            let root = root.clone();
            let artifact = artifact.clone();
            async move {
                let (blobs, _bd) = blob_store();
                IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, None, blobs)
                    .with_language_servers(crate::testing::serverless_languages())
                    .with_structural_only()
                    .with_embedding_units(crate::testing::shipped_embedding_units())
                    .with_language_servers(declared)
                    .with_session_pool(pool)
                    .ingest(&root, artifact, Snapshot::committed(snapshot).unwrap())
                    .await
                    .expect("ingest with a warm peer");
            }
        };
        ingest(1).await;
        assert_eq!(
            call_edges(&storage, &artifact).await,
            [("caller".to_owned(), "target".to_owned())]
        );

        commit_next(
            &root,
            &[(
                "z.rs",
                "pub fn added() -> i32 {\n    0\n}\n\npub fn target() -> i32 {\n    1\n}\n",
            )],
        );
        ingest(2).await;
        assert_eq!(
            pool.starts(),
            1,
            "the server was started over for a commit that reshapes nothing"
        );
        assert_eq!(
            call_edges(&storage, &artifact).await,
            [("caller".to_owned(), "target".to_owned())],
            "the warm server answered from the bytes it held before the commit"
        );
    }

    /// The `calls` edges of `artifact` as (caller name, callee name).
    async fn call_edges(storage: &SqliteStorage, artifact: &ArtifactRef) -> Vec<(String, String)> {
        let scope = Scope::Artifact(artifact.clone());
        let mut names = BTreeMap::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            let node = node.expect("node row");
            names.insert(node.core.id.to_string(), node.core.name.to_string());
        }
        let mut calls = Vec::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            let edge = edge.expect("edge row");
            if edge.relation_kind.as_deref() == Some("calls") {
                calls.push((
                    names[&edge.from.to_string()].clone(),
                    names[&edge.to.to_string()].clone(),
                ));
            }
        }
        calls
    }

    /// A server declared with NO ready signal is gated by the probe alone, so
    /// one still loading answers "calls nothing" and the graph is published
    /// without the edge. The report NAMES that server, so the missing edge is
    /// never mistaken for code that calls nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_with_no_declared_ready_signal_is_named_in_the_report() {
        let artifact = ArtifactRef::new("github.com/me/unsignalled", "main").unwrap();
        let (storage, outcome) = ingest_with_loading_server(
            Script::Loading.servers("rust"),
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
        )
        .await;
        let report = outcome.expect("the probe passes on a server that is still loading");
        assert_eq!(
            report.servers_without_ready_signal,
            [crate::report::ServerWithoutReadySignal {
                language: "rust".to_owned(),
                command: Script::COMMAND.to_owned(),
            }]
        );
        assert_eq!(
            call_edges(&storage, &artifact).await,
            [],
            "this server answers empty while loading: the gap the report names"
        );
        assert_eq!(stored_gap_files(&storage, &artifact).await, None);
    }

    /// Ingests [`LOADING_LIB`] with `servers` under `bounds`; the storage is
    /// returned so a refusal can be shown to have published nothing.
    async fn ingest_with_loading_server(
        servers: LanguageServers,
        bounds: crate::SessionBounds,
        artifact: &ArtifactRef,
    ) -> (
        SqliteStorage,
        Result<IngestReport, IngestError<<PdfiumDocLoader as DocLoader>::Error>>,
    ) {
        ingest_lib_with_server(LOADING_LIB, servers, bounds, artifact).await
    }

    /// [`ingest_with_loading_server`] over `lib` as the one file.
    async fn ingest_lib_with_server(
        lib: &str,
        servers: LanguageServers,
        bounds: crate::SessionBounds,
        artifact: &ArtifactRef,
    ) -> (
        SqliteStorage,
        Result<IngestReport, IngestError<<PdfiumDocLoader as DocLoader>::Error>>,
    ) {
        ingest_files_with_server(&[("lib.rs", lib)], servers, bounds, artifact).await
    }

    /// [`ingest_with_loading_server`] over `files`, each a root-relative path
    /// and its text.
    async fn ingest_files_with_server(
        files: &[(&str, &str)],
        servers: LanguageServers,
        bounds: crate::SessionBounds,
        artifact: &ArtifactRef,
    ) -> (
        SqliteStorage,
        Result<IngestReport, IngestError<<PdfiumDocLoader as DocLoader>::Error>>,
    ) {
        ingest_fixture_with_server(files, servers, bounds, artifact, false).await
    }

    async fn ingest_fixture_with_server(
        files: &[(&str, &str)],
        servers: LanguageServers,
        bounds: crate::SessionBounds,
        artifact: &ArtifactRef,
        committed: bool,
    ) -> (
        SqliteStorage,
        Result<IngestReport, IngestError<<PdfiumDocLoader as DocLoader>::Error>>,
    ) {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        if committed {
            commit_files(&root, files);
            let repo = gix::open(&root).expect("open fixture");
            let tree = repo.head_commit().expect("head").tree_id().expect("tree");
            repo.index_from_tree(tree.as_ref())
                .expect("index from tree")
                .write(gix::index::write::Options::default(), Default::default())
                .expect("write fixture index");
        } else {
            for (path, text) in files {
                std::fs::write(root.join(path), text).expect("write fixture");
            }
        }
        let (_ws, workspace) = workspace_base();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let outcome = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_structural_only()
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                servers
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await;
        (storage, outcome)
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn missing_tool_refuses_ingest_with_server_remedy_and_no_publication() {
        let mut candidate = Script::Missing("textDocument/definition", "").candidate();
        candidate.install_hint = Some("install-custom-toolchain".into());
        candidate.missing_executable_patterns = vec![crate::MissingExecutablePattern {
            prefix: "needed [".into(),
            suffix: "] missing".into(),
        }];
        let servers = LanguageServers::new([("rust".into(), vec![candidate])])
            .with_language_requirements(shipped_requirements());
        let artifact = ArtifactRef::new("fixture/missing-tool", "main").expect("artifact");
        let (storage, outcome) = ingest_with_loading_server(
            servers,
            session_bounds(std::time::Duration::from_secs(5)),
            &artifact,
        )
        .await;
        let error = outcome.expect_err("missing tool refuses ingest");
        assert!(
            matches!(&error, IngestError::CallEdges(CallEdgeError::MissingExecutable(missing))
            if missing.command == Script::COMMAND && missing.executable == "compiler-tool")
        );
        assert!(
            error.to_string().contains("install-custom-toolchain"),
            "{error}"
        );
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "refused ingest published an artifact"
        );
    }

    /// A server still loading when its session opens is WAITED FOR: the call
    /// pass does not start until the server reports its load done, so the edge
    /// is in the graph however long the load took. Asked earlier, this server
    /// answers "calls nothing" and the ingest would publish without the edge.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_still_loading_is_waited_for_not_read_as_calling_nothing() {
        let artifact = ArtifactRef::new("github.com/me/loading", "main").unwrap();
        let load = std::time::Duration::from_millis(1500);
        let (storage, outcome) = ingest_with_loading_server(
            loading_server(load, ""),
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
        )
        .await;
        let report = outcome.expect("ingest with a server that finishes loading");
        assert_eq!(
            report.servers_without_ready_signal,
            [],
            "a server that declares its ready signal is not reported"
        );
        assert_eq!(
            call_edges(&storage, &artifact).await,
            [("caller".to_owned(), "callee".to_owned())],
            "the call pass ran before the server finished loading"
        );
    }

    /// A server that does not finish loading within the declared ready
    /// deadline REFUSES the ingest: the refusal names the server, the file,
    /// the declared bound and its value, names an unloaded project as the
    /// likely cause rather than the machine, and nothing is published.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_slower_than_the_declared_ready_deadline_refuses_the_ingest() {
        let artifact = ArtifactRef::new("github.com/me/too-slow", "main").unwrap();
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.ready_deadline = std::time::Duration::from_millis(300);
        let (storage, outcome) = ingest_with_loading_server(
            loading_server(std::time::Duration::from_secs(3600), ""),
            bounds,
            &artifact,
        )
        .await;
        let error = outcome.expect_err("the server never finishes loading");

        let IngestError::CallEdges(CallEdgeError::TimedOut(timed)) = &error else {
            panic!("expected a call-edge time-bound refusal, got {error:?}");
        };
        assert_eq!(
            (
                timed.language.as_str(),
                timed.command.as_str(),
                timed.path.as_str()
            ),
            ("rust", scripted_server_program().as_str(), "lib.rs")
        );
        assert_eq!(
            (timed.bound, timed.after),
            ("ready_deadline_ms", std::time::Duration::from_millis(300))
        );
        assert!(timed.still_loading, "its own signal said it was loading");
        let text = error.to_string();
        let command = format!("`{}`", scripted_server_program());
        for needle in [
            command.as_str(),
            "lib.rs",
            "ready_deadline_ms = 300 ms",
            "was still loading its project",
            "experimental/serverStatus did not report",
        ] {
            assert!(text.contains(needle), "missing {needle:?} in {text}");
        }
        assert!(
            !text.contains("not told to load"),
            "a server that said it was loading is blamed on its project list: {text}"
        );
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "a refused ingest published the artifact"
        );
    }

    /// A server's own declared ready bound, not the session-wide one, is the
    /// wait for its load: a server slower than the session-wide bound but
    /// within its own passes, and one that outlasts its own shorter bound is
    /// refused naming that bound where its declaration holds it.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_servers_own_ready_bound_is_the_wait_for_its_load() {
        let ms = std::time::Duration::from_millis;
        for (case, session_wide, own, load, passes) in [
            (
                "slower than the session-wide bound, within its own",
                ms(300),
                ms(60_000),
                ms(1_500),
                true,
            ),
            (
                "slower than its own bound, within the session-wide one",
                ms(60_000),
                ms(300),
                ms(3_600_000),
                false,
            ),
        ] {
            let artifact = ArtifactRef::new("github.com/me/own-ready", "main").unwrap();
            let mut bounds = session_bounds(std::time::Duration::from_secs(30));
            bounds.ready_deadline = session_wide;
            let (call_timeout, query_deadline) = (bounds.call_timeout, bounds.query_deadline);
            let servers = loading_server_declared(load, "", move |candidate| {
                crate::lsp::detect::ServerCandidate {
                    query_bounds: Some(crate::lsp::detect::QueryBounds {
                        call_timeout,
                        query_deadline,
                        ready_deadline: Some(own),
                    }),
                    ..quiescent_signal(candidate)
                }
            });
            let (_storage, outcome) = ingest_with_loading_server(servers, bounds, &artifact).await;
            if passes {
                outcome.unwrap_or_else(|e| panic!("{case}: {e}"));
                continue;
            }
            let error = outcome.expect_err(case);
            let IngestError::CallEdges(CallEdgeError::TimedOut(timed)) = &error else {
                panic!("{case}: expected a call-edge time-bound refusal, got {error:?}");
            };
            assert_eq!(
                (timed.bound, timed.after, timed.own_bound),
                ("ready_deadline_ms", own, true),
                "{case}"
            );
            let text = error.to_string();
            assert!(
                text.contains(
                    "`rust` server declaration's query_bounds.ready_deadline_ms = 300 ms"
                ),
                "{case}: {text}"
            );
        }
    }

    /// A server with NO declared ready signal is gated by the probe alone, and
    /// one whose probe never resolves REFUSES the ingest by the same declared
    /// ready deadline a held-back signal does: the refusal names the bound and
    /// its value, its cause says the probe was the half that never came, and
    /// nothing is published.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_probe_that_never_resolves_refuses_by_the_declared_ready_deadline() {
        let artifact = ArtifactRef::new("github.com/me/unresolved", "main").unwrap();
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.call_timeout = std::time::Duration::from_millis(100);
        bounds.ready_deadline = std::time::Duration::from_millis(300);
        let (storage, outcome) = ingest_with_loading_server(
            loading_server_declared(
                std::time::Duration::ZERO,
                "textDocument/definition",
                |candidate| candidate,
            ),
            bounds,
            &artifact,
        )
        .await;
        let error = outcome.expect_err("the server never answers the probe");

        let IngestError::CallEdges(CallEdgeError::TimedOut(timed)) = &error else {
            panic!("expected a call-edge time-bound refusal, got {error:?}");
        };
        assert_eq!(
            (
                timed.language.as_str(),
                timed.command.as_str(),
                timed.path.as_str()
            ),
            ("rust", scripted_server_program().as_str(), "lib.rs")
        );
        assert_eq!(
            timed.request,
            "the readiness probe at the declaration's own name `caller` at lib.rs:1:8",
            "the refusal does not name the place it probed"
        );
        assert_eq!(
            (timed.bound, timed.after),
            ("ready_deadline_ms", std::time::Duration::from_millis(300))
        );
        assert!(
            timed.cause.contains("unresolved after"),
            "the cause does not name the probe: {}",
            timed.cause
        );
        assert!(!timed.still_loading, "no signal said it was loading");
        assert!(
            error.to_string().contains("not told to load"),
            "the control: a probe that never resolved names the project list: {error}"
        );
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "a refused ingest published the artifact"
        );
    }

    /// A file whose only imported name comes from a package: no project file
    /// declares `take`.
    const PACKAGE_ONLY_LIB: &str =
        "use std::mem::take;\n\npub fn caller(v: &mut Vec<i32>) -> Vec<i32> {\n    take(v)\n}\n";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_import_after_a_macro_lead_does_not_suppress_later_uses() {
        let artifact = ArtifactRef::new("github.com/me/later-import", "main").unwrap();
        let source = "use std::mem::{take, swap, replace};\npub fn caller() {\n    vec![take,\n        swap,\n        replace, take, replace, take, replace, take, replace];\n}\n";
        let mut args = vec!["0".to_owned()];
        args.extend(crate::testing::hold(
            "textDocument/definition",
            "        swap,",
            &[100],
        ));
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.call_timeout = std::time::Duration::from_millis(300);
        bounds.query_deadline = bounds.call_timeout;
        let (_, outcome) = ingest_lib_with_server(
            source,
            scripted_server(&args, quiescent_signal),
            bounds,
            &artifact,
        )
        .await;
        let gaps = outcome.unwrap().unresolved_imports;
        assert_eq!(gaps.len(), 9, "{gaps:?}");
        let missed: Vec<_> = gaps
            .iter()
            .filter(|gap| gap.reason.is_some())
            .map(|gap| gap.name.as_str())
            .collect();
        assert_eq!(missed, ["swap"], "{gaps:?}");
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_import_macro_lead_leaves_only_its_siblings_unasked() {
        let artifact = ArtifactRef::new("github.com/me/macro-imports", "main").unwrap();
        let source = "use std::mem::{take, swap, replace, drop};\npub fn caller() {\n    drop(1);\n    vec![take, swap, replace];\n}\n";
        let mut args = vec!["0".to_owned()];
        let logs = TempDir::new().unwrap();
        let log = utf8_root(&logs).join("requests.jsonl");
        args.extend(crate::testing::request_log(&log));
        args.extend(crate::testing::hold(
            "textDocument/definition",
            "vec![take",
            &[100],
        ));
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.call_timeout = std::time::Duration::from_millis(300);
        bounds.query_deadline = bounds.call_timeout;
        let (_, outcome) = ingest_lib_with_server(
            source,
            scripted_server(&args, quiescent_signal),
            bounds,
            &artifact,
        )
        .await;
        let gaps = outcome.unwrap().unresolved_imports;
        assert_eq!(gaps.len(), 4, "{gaps:?}");
        let positions: BTreeSet<_> = std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|entry| {
                entry["method"] == "textDocument/definition" && entry["position"]["line"] == 3
            })
            .map(|entry| entry["position"]["character"].as_u64().unwrap())
            .collect();
        assert_eq!(
            positions,
            BTreeSet::from([9]),
            "only take reaches the server"
        );
        for (name, why) in [
            ("drop", None),
            (
                "take",
                Some("The language server did not answer before the deadline."),
            ),
            (
                "swap",
                Some("This macro's first lookup reached its deadline."),
            ),
            (
                "replace",
                Some("This macro's first lookup reached its deadline."),
            ),
        ] {
            assert!(
                gaps.iter()
                    .any(|gap| gap.name == name && gap.reason.as_deref() == why),
                "{name}: {gaps:?}"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_import_session_stops_after_two_deadlines() {
        let artifact = ArtifactRef::new("github.com/me/bounded-imports", "main").unwrap();
        let source = format!(
            "use std::mem::take;\npub fn caller(v: &mut Vec<i32>) {{\n{}}}\n",
            // Separate scopes keep the lookups independent across batches.
            "    { take(v); }\n".repeat(12)
        );
        let mut args = vec!["0".to_owned()];
        args.extend(crate::testing::hold(
            "textDocument/definition",
            "take(v)",
            &[100],
        ));
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.call_timeout = std::time::Duration::from_millis(300);
        bounds.query_deadline = bounds.call_timeout;
        let (_, outcome) = ingest_lib_with_server(
            &source,
            scripted_server(&args, quiescent_signal),
            bounds,
            &artifact,
        )
        .await;
        let gaps = outcome
            .expect("publish incomplete imports")
            .unresolved_imports;
        assert_eq!(gaps.len(), 12);
        assert_eq!(
            gaps[0].reason.as_deref(),
            Some("The language server did not answer before the deadline.")
        );
        assert_eq!(
            gaps[1].reason.as_deref(),
            Some("The language server did not answer before the deadline.")
        );
        assert!(
            gaps[4..].iter().all(|gap| gap.reason.as_deref()
                == Some("This lookup was not sent after two deadlines.")),
            "{gaps:?}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_interrupted_silent_import_can_be_abandoned_before_ingesting_again() {
        let dir = TempDir::new().unwrap();
        let root = utf8_root(&dir);
        std::fs::write(root.join("lib.rs"), "mod b;\nuse b::{anchor, target};\npub fn caller() -> i32 {\n    anchor()\n        + target()\n}\n").unwrap();
        std::fs::write(
            root.join("b.rs"),
            "pub fn anchor() -> i32 { 1 }\npub fn target() -> i32 { 2 }\n",
        )
        .unwrap();
        let artifact = ArtifactRef::new("github.com/me/interrupted", "main").unwrap();
        let version = Snapshot::committed(1).unwrap();
        let storage = embedding_store().await;
        let (_ws, workspace) = workspace_base();
        let (_blobs, blob_dir) = blob_store();
        let pipeline = |silent| {
            let mut args = vec!["0".to_owned()];
            args.extend(resolves(&[]));
            if silent {
                args.extend(crate::testing::hold(
                    "textDocument/definition",
                    "+ target()",
                    &[2],
                ));
            }
            let mut bounds = session_bounds(std::time::Duration::from_secs(30));
            bounds.call_timeout = std::time::Duration::from_millis(300);
            bounds.query_deadline = bounds.call_timeout;
            let servers = scripted_server(&args, quiescent_signal)
                .in_workspace_root(workspace.clone())
                .with_session_bounds(bounds)
                .with_session_pool_policy(warm(std::time::Duration::ZERO));
            embedding_pipeline(storage.clone(), FsBlobStore::new(utf8_root(&blob_dir)))
                .with_language_servers(servers)
        };
        let first = pipeline(true);
        first.arm_test_stop_after_candidate_apply();
        let stopped = first
            .ingest(&root, artifact.clone(), version)
            .await
            .unwrap_err();
        assert!(
            matches!(stopped, IngestError::TestStopAfterCandidateApply),
            "{stopped}"
        );
        let retry = pipeline(false);
        let conflict = retry
            .ingest(&root, artifact.clone(), version)
            .await
            .unwrap_err();
        assert!(
            matches!(
                conflict,
                IngestError::InterruptedConflict {
                    source: StorageError::IngestDigestConflict { .. },
                    ..
                }
            ),
            "{conflict}"
        );
        Storage::abandon_ingest_candidate(&storage, &artifact, version)
            .await
            .expect("abandon unpublished candidate");
        let (nodes, edges) = open_graph(&storage, &artifact).await;
        assert!(
            nodes.is_empty() && edges.is_empty(),
            "partial graph left behind"
        );
        let report = retry
            .ingest(&root, artifact.clone(), version)
            .await
            .expect("fresh ingest after abandon");
        assert!(report.unresolved_imports.is_empty());
        let (nodes, edges) = open_graph(&storage, &artifact).await;
        assert!(!nodes.is_empty() && !edges.is_empty());
        assert!(conflict.to_string().contains("hylla ingest abandon --artifact-id github.com/me/interrupted --branch main --candidate 1000000"), "{conflict}");
        let finalized = retry
            .ingest_with_operation_identity(&root, artifact, version, b"different-operation")
            .await
            .unwrap_err();
        assert!(
            matches!(
                finalized,
                IngestError::CheckpointApply(StorageError::IngestDigestConflict { .. })
            ),
            "{finalized}"
        );
        assert!(
            !finalized.to_string().contains("hylla ingest abandon"),
            "{finalized}"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_import_keeps_only_an_unchanged_units_surviving_targets() {
        for case in [
            "unchanged",
            "changed unit",
            "deleted target",
            "shifted unit",
            "other block",
            "sibling body",
            "file import",
            "module import",
        ] {
            let dir = TempDir::new().unwrap();
            let root = utf8_root(&dir);
            let source = "mod b;\nuse b::{anchor, target};\npub fn caller() -> i32 {\n    anchor()\n        + target()\n}\n";
            let source = match case {
                "module import" => format!(
                    "mod b;\nmod inner {{\n{}\n}}",
                    source.replace("mod b;\nuse b::", "use crate::b::")
                ),
                "other block" => {
                    format!("{source}mod other {{ use crate::b::target; fn f() {{}} }}\n")
                }
                "sibling body" => format!("{source}fn sibling() {{ let _ = 1; }}\n"),
                _ => source.to_owned(),
            };
            let anchor = "pub fn anchor() -> i32 { 1 }\n";
            std::fs::write(root.join("lib.rs"), &source).unwrap();
            std::fs::write(
                root.join("b.rs"),
                format!("{anchor}pub fn target() -> i32 {{ 2 }}\n"),
            )
            .unwrap();
            let artifact = ArtifactRef::new("github.com/me/retain-import", "main").unwrap();
            let scope = Scope::Artifact(artifact.clone());
            let storage = embedding_store().await;
            let (_ws, workspace) = workspace_base();
            let (_blobs, blob_dir) = blob_store();
            let unit = |file: &str, name: &str| {
                hylla_model::NodeIdBuilder::new(&artifact)
                    .segment(file)
                    .segment(name)
                    .build()
            };
            let caller = if case == "module import" {
                hylla_model::NodeIdBuilder::new(&artifact)
                    .segment("lib.rs")
                    .segment("inner")
                    .segment("caller")
                    .build()
            } else {
                unit("lib.rs", "caller")
            };
            let target = unit("b.rs", "target");
            for snapshot in 1..=4 {
                if matches!(snapshot, 2 | 3) {
                    match case {
                        "file import" | "module import" => std::fs::write(
                            root.join("lib.rs"),
                            source
                                .replace("b::{anchor, target}", "b::anchor; use crate::c::target"),
                        )
                        .unwrap(),
                        "other block" => std::fs::write(
                            root.join("lib.rs"),
                            source.replace("b::target", "c::target"),
                        )
                        .unwrap(),
                        "sibling body" => std::fs::write(
                            root.join("lib.rs"),
                            source.replace("let _ = 1", "let _ = 123"),
                        )
                        .unwrap(),
                        "changed unit" => std::fs::write(
                            root.join("lib.rs"),
                            source.replace("+ target()", "+ target() + 1"),
                        )
                        .unwrap(),
                        "deleted target" => std::fs::write(root.join("b.rs"), anchor).unwrap(),
                        "shifted unit" => std::fs::write(
                            root.join("lib.rs"),
                            format!("pub fn sibling() {{}}\n{source}"),
                        )
                        .unwrap(),
                        _ => {}
                    }
                }
                let bounds = session_bounds(std::time::Duration::from_secs(30));
                let pipeline = || {
                    let servers = Script::Imports(match snapshot {
                        1 => ImportAnswer::Found,
                        2 | 3 => ImportAnswer::Silent,
                        _ => ImportAnswer::Refused,
                    })
                    .rust()
                    .in_workspace_root(workspace.clone())
                    .with_session_bounds(bounds.clone())
                    .with_session_pool_policy(warm(std::time::Duration::ZERO));
                    pipeline(storage.clone(), FsBlobStore::new(utf8_root(&blob_dir)))
                        .with_content_embedding(crate::testing::content_embedding_runtime())
                        .with_embedding_units(crate::testing::shipped_embedding_units())
                        .with_language_servers(servers)
                };
                let version = Snapshot::committed(snapshot).unwrap();
                if snapshot == 2 && case == "shifted unit" {
                    let first = pipeline();
                    first.arm_test_stop_after_candidate_apply();
                    let stopped = first
                        .ingest(&root, artifact.clone(), version)
                        .await
                        .unwrap_err();
                    assert!(
                        matches!(stopped, IngestError::TestStopAfterCandidateApply),
                        "{stopped}"
                    );
                }
                let report = pipeline()
                    .ingest(&root, artifact.clone(), version)
                    .await
                    .expect("ingest");
                let mut rows = storage.edges(hylla_model::EdgeQuery {
                    scope: Some(scope.clone()),
                    from: Some(caller.clone()),
                    ..Default::default()
                });
                let mut starts = Vec::new();
                while let Some(edge) = rows.next().await {
                    let edge = edge.unwrap();
                    if edge.to == target && edge.relation_kind.as_deref() == Some("imports") {
                        starts.push(edge.version.snapshot_start);
                    }
                }
                drop(rows);
                if snapshot == 2 && matches!(case, "shifted unit" | "other block" | "sibling body")
                {
                    assert_eq!(
                        starts.len(),
                        1,
                        "{case}: an unrelated edit must not lose the link"
                    );
                } else if snapshot == 1 || (snapshot < 4 && case == "unchanged") {
                    assert_eq!(
                        starts,
                        [Snapshot::committed(1).unwrap()],
                        "{case} snapshot {snapshot}"
                    );
                } else {
                    assert!(starts.is_empty(), "{case} snapshot {snapshot}: {starts:?}");
                }
                if snapshot == 1 {
                    summarize(&storage, &scope, &caller, "known target").await;
                } else if snapshot < 4 {
                    assert!(
                        report
                            .unresolved_imports
                            .iter()
                            .any(|g| g.name == "target" && g.reason.is_some())
                    );
                    if case == "unchanged" {
                        let node = storage.get_node(&scope, &caller).await.unwrap();
                        assert_eq!(node.enrichment.unwrap().summary, "known target");
                    } else {
                        break;
                    }
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_import_is_named_in_the_published_receipt() {
        let artifact = ArtifactRef::new("github.com/me/silent-import", "main").unwrap();
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.call_timeout = std::time::Duration::from_millis(300);
        bounds.query_deadline = std::time::Duration::from_millis(300);
        let mut args = vec!["0".to_owned()];
        // Only the use is silent. The declaration and readiness probes still answer.
        args.extend(crate::testing::hold(
            "textDocument/definition",
            "take(v)",
            &[2],
        ));
        let (storage, outcome) = ingest_fixture_with_server(
            &[("lib.rs", PACKAGE_ONLY_LIB)],
            scripted_server(&args, quiescent_signal),
            bounds,
            &artifact,
            true,
        )
        .await;
        let report = outcome.expect("one unanswered import must not discard the graph");
        assert_eq!(
            stored_gap_files(&storage, &artifact).await,
            Some(BTreeSet::from([Utf8PathBuf::from("lib.rs")]))
        );
        assert!(Storage::get_artifact(&storage, &artifact).await.is_ok());
        assert_eq!(
            serde_json::to_value(report.unresolved_imports).unwrap(),
            serde_json::json!([{
                "path": "lib.rs", "line": 4, "name": "take", "language": "rust",
                "reason": "The language server did not answer before the deadline."
            }])
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_import_reports_only_the_first_follow_up_reason_per_use() {
        let artifact = ArtifactRef::new("github.com/me/two-answers", "main").unwrap();
        let source = "pub fn anchor() {}\npub struct Foo;\npub struct Other;\npub struct Third;\nmod named {\n    use super::Foo;\n    fn builds() {\n        let _made = Foo;\n    }\n}\n";
        let mut args = vec![
            "0".to_owned(),
            "--extra-definitions".to_owned(),
            r#"{"let _made":["Other","Third"]}"#.to_owned(),
        ];
        args.extend(crate::testing::hold(
            "textDocument/definition",
            "pub struct",
            &[100],
        ));
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.call_timeout = std::time::Duration::from_millis(300);
        bounds.query_deadline = bounds.call_timeout;
        let (_, outcome) = ingest_lib_with_server(
            source,
            scripted_server(&args, quiescent_signal),
            bounds,
            &artifact,
        )
        .await;
        let gaps = outcome.unwrap().unresolved_imports;
        assert_eq!(gaps.len(), 1, "{gaps:?}");
        assert_eq!(gaps[0].name, "Foo");
        assert_eq!(
            gaps[0].reason.as_deref(),
            Some("The language server did not answer before the deadline.")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_import_follow_up_keeps_the_known_target_and_is_asked_next_ingest() {
        let dir = TempDir::new().unwrap();
        let root = utf8_root(&dir);
        std::fs::write(
            root.join("lib.rs"),
            "pub fn anchor() {}\npub struct Foo;\nmod named {\n    use super::Foo;\n    fn builds() {\n        let _made = Foo;\n    }\n}\n",
        )
        .unwrap();
        let artifact = ArtifactRef::new("github.com/me/silent-follow-up", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (_ws, workspace) = workspace_base();
        let (_blobs, blob_dir) = blob_store();
        for snapshot in [1, 2] {
            let mut args = vec!["0".to_owned()];
            args.extend(resolves(&[]));
            if snapshot == 1 {
                args.extend(crate::testing::hold(
                    "textDocument/definition",
                    "pub struct Foo",
                    &[2],
                ));
            }
            let mut bounds = session_bounds(std::time::Duration::from_secs(30));
            bounds.call_timeout = std::time::Duration::from_millis(300);
            bounds.query_deadline = std::time::Duration::from_millis(300);
            let servers = scripted_server(&args, quiescent_signal)
                .in_workspace_root(workspace.clone())
                .with_session_bounds(bounds)
                .with_session_pool_policy(warm(std::time::Duration::ZERO));
            let report = IngestPipeline::<_, PdfiumDocLoader, _>::new(
                storage.clone(),
                None,
                FsBlobStore::new(utf8_root(&blob_dir)),
            )
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(servers)
            .with_structural_only()
            .ingest(
                &root,
                artifact.clone(),
                Snapshot::committed(snapshot).unwrap(),
            )
            .await
            .expect("ingest the unchanged file");
            if snapshot == 1 {
                let [gap] = report.unresolved_imports.as_slice() else {
                    panic!("expected one gap: {:?}", report.unresolved_imports);
                };
                assert_eq!(
                    (gap.path.as_str(), gap.line, gap.name.as_str()),
                    ("lib.rs", 6, "Foo")
                );
                assert!(gap.reason.is_some());
            } else {
                assert!(report.unresolved_imports.is_empty());
            }
            let mut rows = storage.edges(hylla_model::EdgeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            });
            let mut references = Vec::new();
            while let Some(edge) = rows.next().await {
                let edge = edge.unwrap();
                if edge.algo_provenance.as_str()
                    == crate::lsp::imports::LSP_SAME_FILE_REFERENCES_PROVENANCE
                {
                    references.push(edge);
                }
            }
            assert_eq!(references.len(), 1, "snapshot {snapshot}: {references:?}");
        }
    }

    /// A server that answers, but places every imported name from a package
    /// inside the file using it, cannot find those packages. The ingest is
    /// never refused for it: it publishes WITHOUT waiting out the
    /// declared ready deadline, and names each such use, per file, in its
    /// report.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_that_follows_no_package_import_out_of_its_file_ingests_and_names_it() {
        let artifact = ArtifactRef::new("github.com/me/packages-only", "main").unwrap();
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.ready_deadline = std::time::Duration::from_secs(60);
        let started = std::time::Instant::now();
        let (storage, outcome) = ingest_lib_with_server(
            PACKAGE_ONLY_LIB,
            loading_server_declared(std::time::Duration::ZERO, "", |candidate| candidate),
            bounds,
            &artifact,
        )
        .await;
        let report = outcome.expect("package-only imports are never a refusal");
        assert!(
            started.elapsed() < std::time::Duration::from_secs(20),
            "the ingest waited {:?} of a 60 s ready deadline",
            started.elapsed()
        );
        assert_eq!(
            report.unresolved_imports,
            [crate::lsp::imports::UnresolvedImport {
                path: "lib.rs".into(),
                line: 4,
                name: "take".into(),
                language: "rust".into(),
                reason: None,
            }]
        );
        assert!(
            Storage::get_artifact(&storage, &artifact).await.is_ok(),
            "the ingest did not publish the artifact"
        );
    }

    /// What the next ingest reads of the base's stored gap files: the
    /// finalized seed of the ingest that published the head.
    async fn stored_gap_files(
        storage: &SqliteStorage,
        artifact: &ArtifactRef,
    ) -> Option<BTreeSet<Utf8PathBuf>> {
        let head = Storage::get_artifact(storage, artifact)
            .await
            .expect("the ingest published the artifact")
            .latest_version;
        let checkpoint = Storage::ingest_checkpoint(storage, artifact)
            .await
            .expect("checkpoint read")
            .expect("the ingest's checkpoint");
        checkpoint_receipt::finalized_base_seed(Some(&checkpoint), Some(head))
            .expect("the published ingest's seed decodes")
            .gap_files
    }

    /// An import the server could not follow is stored by its file with the
    /// graph, so the next ingest can ask that file again.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unresolved_import_stores_its_file_as_a_gap_file() {
        let artifact = ArtifactRef::new("github.com/me/gap-file-import", "main").unwrap();
        let (storage, outcome) = ingest_fixture_with_server(
            &[("lib.rs", PACKAGE_ONLY_LIB)],
            Script::Ready.rust(),
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
            true,
        )
        .await;
        let report = outcome.expect("package-only imports are never a refusal");
        assert_eq!(report.unresolved_imports.len(), 1, "{report:?}");
        assert_eq!(
            stored_gap_files(&storage, &artifact).await,
            Some(BTreeSet::from([Utf8PathBuf::from("lib.rs")]))
        );
    }

    /// The same server, declaring the signal it reports its load with, is
    /// ready on any answer once that signal holds, as `await_ready_by` judges
    /// a signalled server: a package's own declaration can be in the file.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_signalled_server_is_ready_on_a_package_import_answered_in_its_own_file() {
        let artifact = ArtifactRef::new("github.com/me/packages-only-signalled", "main").unwrap();
        let (_storage, outcome) = ingest_lib_with_server(
            PACKAGE_ONLY_LIB,
            Script::Ready.rust(),
            session_bounds(std::time::Duration::from_secs(30)),
            &artifact,
        )
        .await;
        outcome.expect("a signalled server's answer counts once its signal holds");
    }

    /// Silence is not evidence of an empty call list. Publish with a gap
    /// (Ashoka's contract, board comment 1fcb7156-abad-4218-ae86-b0eb5bf8d9e1).
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unanswered_call_hierarchy_request_publishes_a_named_gap() {
        let artifact = ArtifactRef::new("github.com/me/silent", "main").unwrap();
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.call_timeout = std::time::Duration::from_millis(200);
        bounds.query_deadline = std::time::Duration::from_millis(300);
        let lib = format!("{LOADING_LIB}\npub trait Marker {{}}\n");
        let (storage, outcome) = ingest_fixture_with_server(
            &[("lib.rs", &lib)],
            loading_server(std::time::Duration::ZERO, "callHierarchy/outgoingCalls"),
            bounds,
            &artifact,
            true,
        )
        .await;
        let report = outcome.expect("a silent outgoing call must not discard the graph");
        assert_eq!(report.call_hierarchy_gaps.len(), 2);
        for gap in report.call_hierarchy_gaps {
            assert_eq!(gap.path.as_deref(), Some("lib.rs"));
            assert_eq!(
                gap.reason.as_deref(),
                Some("The language server did not answer before the deadline.")
            );
        }
        assert_eq!(
            stored_gap_files(&storage, &artifact).await,
            Some(BTreeSet::from([Utf8PathBuf::from("lib.rs")]))
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_call_keeps_only_a_target_still_exposed_by_its_facade() {
        for (case, replacement, retain) in [
            ("redirected", Some("pub use crate::b::run;\n"), false),
            ("deleted", None, false),
            ("unrelated", Some("pub use crate::b::Other;\n"), true),
            (
                "comment",
                Some("// Public API\npub use crate::a::run;\n"),
                true,
            ),
        ] {
            let dir = TempDir::new().unwrap();
            let root = utf8_root(&dir);
            // Readiness needs a cross-file probe even when the facade is gone.
            let lib = "mod a;\nmod b;\nmod facade;\nmod other;\nuse a::anchor;\npub fn probe() { anchor(); }\nuse facade::run;\npub fn caller() {\n    run();\n}\n";
            let implementation = "pub fn run() {}\npub struct Other;\npub fn anchor() {}\n";
            for (path, source) in [
                ("lib.rs", lib),
                ("a.rs", implementation),
                ("b.rs", implementation),
                ("facade.rs", "pub use crate::a::run;\n"),
                ("other.rs", "pub use crate::a::Other;\n"),
            ] {
                std::fs::write(root.join(path), source).unwrap();
            }
            let artifact = ArtifactRef::new("github.com/me/call-facade", "main").unwrap();
            let caller = hylla_model::NodeIdBuilder::new(&artifact)
                .segment("lib.rs")
                .segment("caller")
                .build();
            let target = hylla_model::NodeIdBuilder::new(&artifact)
                .segment("a.rs")
                .segment("run")
                .build();
            let storage = embedding_store().await;
            let (_ws, workspace) = workspace_base();
            let (_blobs, blob_dir) = blob_store();
            for snapshot in [1, 2] {
                let mut args = vec!["0".to_owned()];
                if snapshot == 2 {
                    let file = if case == "unrelated" {
                        "other.rs"
                    } else {
                        "facade.rs"
                    };
                    match replacement {
                        Some(text) => std::fs::write(root.join(file), text).unwrap(),
                        None => std::fs::remove_file(root.join(file)).unwrap(),
                    }
                    args.extend(crate::testing::hold(
                        "textDocument/prepareCallHierarchy",
                        "fn caller",
                        &[100],
                    ));
                }
                let run = match (snapshot, case) {
                    (2, "redirected") => "b.rs#run",
                    (2, "deleted") => {
                        args.extend(crate::testing::refuse(
                            "textDocument/definition",
                            "run();",
                            "no target",
                        ));
                        "a.rs#run"
                    }
                    _ => "a.rs#run",
                };
                args.extend(crate::testing::calls(&[("lib.rs#caller", run)]));
                args.extend(resolves(&[
                    ("anchor();", "a.rs#anchor"),
                    ("use a::anchor", "a.rs#anchor"),
                    ("use facade::run", run),
                    ("run();", run),
                    ("crate::a::run", "a.rs#run"),
                    ("crate::b::run", "b.rs#run"),
                    ("crate::a::Other", "a.rs#Other"),
                    ("crate::b::Other", "b.rs#Other"),
                ]));
                let mut bounds = session_bounds(std::time::Duration::from_secs(30));
                bounds.call_timeout = std::time::Duration::from_millis(300);
                bounds.query_deadline = bounds.call_timeout;
                let servers = scripted_server(&args, quiescent_signal)
                    .in_workspace_root(workspace.clone())
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO));
                let report =
                    embedding_pipeline(storage.clone(), FsBlobStore::new(utf8_root(&blob_dir)))
                        .with_language_servers(servers)
                        .ingest(
                            &root,
                            artifact.clone(),
                            Snapshot::committed(snapshot).unwrap(),
                        )
                        .await
                        .unwrap();
                if snapshot == 2 {
                    assert!(
                        report.call_hierarchy_gaps.iter().any(|gap| {
                            gap.node_id == caller.to_string()
                                && gap.path.as_deref() == Some("lib.rs")
                                && gap.reason.as_deref()
                                    == Some(
                                        "The language server did not answer before the deadline.",
                                    )
                        }),
                        "{case}: {:?}",
                        report.call_hierarchy_gaps
                    );
                }
                let mut rows = storage.edges(hylla_model::EdgeQuery {
                    scope: Some(Scope::Artifact(artifact.clone())),
                    from: Some(caller.clone()),
                    ..Default::default()
                });
                let mut targets = Vec::new();
                while let Some(edge) = rows.next().await {
                    let edge = edge.unwrap();
                    if edge.relation_kind.as_deref() == Some("calls") {
                        targets.push(edge.to);
                    }
                }
                if snapshot == 1 || retain {
                    assert_eq!(
                        targets.as_slice(),
                        std::slice::from_ref(&target),
                        "{case} snapshot {snapshot}"
                    );
                } else {
                    assert!(targets.is_empty(), "{case}: {targets:?}");
                }
            }
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn silence_after_call_readiness_publishes_unsent_imports() {
        let artifact = ArtifactRef::new("github.com/me/silent-after-ready", "main").unwrap();
        let mut args = vec![
            "0".to_owned(),
            "textDocument/prepareCallHierarchy".to_owned(),
        ];
        args.extend(resolves(&[("run();", "b.rs#run")]));
        // Answer warm-up and call readiness, then leave every definition pending.
        args.extend(crate::testing::hold(
            "textDocument/definition",
            "run();",
            &[1, 1, 1000],
        ));
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.call_timeout = std::time::Duration::from_millis(300);
        bounds.query_deadline = bounds.call_timeout;
        bounds.ready_deadline = std::time::Duration::from_millis(900);
        let (_, outcome) = ingest_files_with_server(
            &[
                ("lib.rs", "use b::run;\npub fn caller() {\n    run();\n}\n"),
                ("b.rs", "pub fn run() {}\n"),
            ],
            scripted_server(&args, quiescent_signal),
            bounds,
            &artifact,
        )
        .await;
        let report = outcome.expect("publish after silence");
        assert_eq!(report.call_hierarchy_gaps.len(), 2);
        assert_eq!(report.unresolved_imports.len(), 1);
        let gap = &report.unresolved_imports[0];
        assert_eq!(gap.path.as_str(), "lib.rs");
        assert_eq!(
            gap.reason.as_deref(),
            Some("This lookup was not sent after two deadlines.")
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn two_silent_calls_do_not_stop_the_import_pass() {
        let artifact = ArtifactRef::new("github.com/me/import-after-calls", "main").unwrap();
        let mut args = vec!["0".to_owned(), "callHierarchy/outgoingCalls".to_owned()];
        args.extend(crate::testing::calls(&[("caller", "b.rs#run")]));
        args.extend(resolves(&[("run();", "b.rs#run")]));
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.call_timeout = std::time::Duration::from_millis(300);
        bounds.query_deadline = bounds.call_timeout;
        let (storage, outcome) = ingest_files_with_server(
            &[
                (
                    "lib.rs",
                    "mod b;\nuse b::run;\npub fn caller() {\n    run();\n}\n",
                ),
                ("b.rs", "pub fn run() {}\n"),
            ],
            scripted_server(&args, quiescent_signal),
            bounds,
            &artifact,
        )
        .await;
        let report = outcome.unwrap();
        let caller = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("lib.rs")
            .segment("caller")
            .build();
        let target = hylla_model::NodeIdBuilder::new(&artifact)
            .segment("b.rs")
            .segment("run")
            .build();
        let gaps = report.call_hierarchy_gaps;
        assert_eq!(gaps.len(), 2, "{gaps:?}");
        for id in [&caller, &target] {
            assert!(
                gaps.iter().any(|gap| gap.node_id == id.to_string()
                    && gap.reason.as_deref()
                        == Some("The language server did not answer before the deadline.")),
                "{gaps:?}"
            );
        }
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(Scope::Artifact(artifact)),
            from: Some(caller),
            ..Default::default()
        });
        let mut imports = Vec::new();
        while let Some(edge) = rows.next().await {
            let edge = edge.unwrap();
            if edge.relation_kind.as_deref() == Some("imports") {
                imports.push(edge.to);
            }
        }
        assert_eq!(imports, [target]);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_silent_call_keeps_an_unchanged_call_until_a_complete_answer() {
        let dir = TempDir::new().unwrap();
        let root = utf8_root(&dir);
        let artifact = ArtifactRef::new("github.com/me/retain-call", "main").unwrap();
        let storage = embedding_store().await;
        let (_ws, workspace) = workspace_base();
        let (_blobs, blob_dir) = blob_store();
        for (snapshot, silent, changed, expected) in [
            (1, false, false, true),
            (2, true, false, true),
            (3, true, true, false),
            (4, false, true, true),
        ] {
            let source = if changed {
                LOADING_LIB.replace("    callee()", "    1 + callee()")
            } else {
                LOADING_LIB.to_owned()
            };
            std::fs::write(root.join("lib.rs"), source).unwrap();
            let mute = if silent {
                "callHierarchy/outgoingCalls"
            } else {
                ""
            };
            let mut bounds = session_bounds(std::time::Duration::from_secs(30));
            bounds.call_timeout = std::time::Duration::from_millis(300);
            bounds.query_deadline = bounds.call_timeout;
            let servers = loading_server(std::time::Duration::ZERO, mute)
                .in_workspace_root(workspace.clone())
                .with_session_bounds(bounds)
                .with_session_pool_policy(warm(std::time::Duration::ZERO));
            let report =
                embedding_pipeline(storage.clone(), FsBlobStore::new(utf8_root(&blob_dir)))
                    .with_language_servers(servers)
                    .ingest(
                        &root,
                        artifact.clone(),
                        Snapshot::committed(snapshot).unwrap(),
                    )
                    .await
                    .unwrap();
            assert_eq!(
                report.call_hierarchy_gaps.is_empty(),
                !silent,
                "snapshot {snapshot}"
            );
            let at = SnapshotPredicate::At(Snapshot::committed(snapshot).unwrap());
            let start = hylla_model::NodeIdBuilder::new(&artifact)
                .segment("lib.rs")
                .segment("caller")
                .build();
            let note = CallCoverage::new(Arc::new(storage.clone()))
                .calls_not_answered(&artifact, at, &start, |_, _| true)
                .await;
            if silent {
                let Some(CallsNotAnswered::Gaps {
                    functions: 2,
                    examples,
                    ..
                }) = note
                else {
                    panic!("snapshot {snapshot}: {note:?}")
                };
                assert_eq!(examples[0].0, start.as_str());
            } else {
                assert!(note.is_none(), "snapshot {snapshot}: {note:?}");
            }
            let edges = call_edges(&storage, &artifact).await;
            if expected {
                assert_eq!(
                    edges,
                    [("caller".to_owned(), "callee".to_owned())],
                    "snapshot {snapshot}"
                );
            } else {
                assert!(edges.is_empty(), "snapshot {snapshot}: {edges:?}");
            }
        }
    }

    /// A server that withdraws its ready signal in the middle of the call pass
    /// and never restores it refuses the ingest by the declared query
    /// deadline as a server NOT READY: the refusal names the request, the
    /// file, the signal that did not hold, the bound, its value and the
    /// setting that declares it. Nothing it answered meanwhile is taken, and
    /// nothing is published.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_server_that_stops_being_ready_mid_pass_refuses_by_the_declared_query_deadline() {
        let artifact = ArtifactRef::new("github.com/me/never-ready-again", "main").unwrap();
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.query_deadline = std::time::Duration::from_millis(300);
        let (storage, outcome) = ingest_with_loading_server(
            scripted_server(
                &["0".to_owned(), String::new(), "3600000".to_owned()],
                quiescent_signal,
            ),
            bounds,
            &artifact,
        )
        .await;
        let error = outcome.expect_err("the server never finishes its reload");

        let IngestError::CallEdges(CallEdgeError::NotReady(not_ready)) = &error else {
            panic!("expected a call-edge not-ready refusal, got {error:?}");
        };
        assert_eq!(
            (
                not_ready.language.as_str(),
                not_ready.command.as_str(),
                not_ready.path.as_str(),
                not_ready.request.as_str()
            ),
            (
                "rust",
                scripted_server_program().as_str(),
                "lib.rs",
                "`textDocument/prepareCallHierarchy`"
            )
        );
        assert_eq!(
            (not_ready.bound, not_ready.after),
            ("query_deadline_ms", std::time::Duration::from_millis(300))
        );
        assert_eq!(
            not_ready.signal.as_deref(),
            Some(r#"`experimental/serverStatus` {"quiescent":true}"#)
        );
        assert!(not_ready.withdrawals >= 1, "{not_ready:?}");
        let told = error.to_string();
        for needle in [
            "lsp.session_bounds.query_deadline_ms = 300 ms",
            "did not hold",
            r#"hylla settings set lsp.session_bounds '{"query_deadline_ms": <ms>}'"#,
        ] {
            assert!(told.contains(needle), "missing {needle:?} in {told}");
        }
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "a refused ingest published the artifact"
        );
    }

    /// Failed toolchain state must not survive into an install-and-retry ingest.
    #[tokio::test(flavor = "multi_thread")]
    async fn missing_tool_failure_is_not_kept_in_the_warm_pool() {
        failed_pool_retention(true).await;
    }

    /// Other failures retain the session when the declared policy keeps it warm.
    #[tokio::test(flavor = "multi_thread")]
    async fn non_missing_failure_is_kept_in_the_warm_pool() {
        failed_pool_retention(false).await;
    }

    async fn failed_pool_retention(missing: bool) {
        let failure = if missing {
            "needed [compiler-tool] missing"
        } else {
            "ordinary query failure"
        };
        let dir = TempDir::new().expect("repo");
        let root = utf8_root(&dir);
        commit_main(
            &root,
            &[("Cargo.toml", ROOT_LIB_MANIFEST), ("lib.rs", LOADING_LIB)],
        );
        let (_ws, workspace) = workspace_base();
        let mut candidate = loading_server_candidate(
            &[
                ["0".to_owned(), String::new()].as_slice(),
                &refuse("textDocument/definition", "", failure),
            ]
            .concat(),
        );
        candidate.missing_executable_patterns = vec![crate::MissingExecutablePattern {
            prefix: "needed [".into(),
            suffix: "] missing".into(),
        }];
        let mut bounds = session_bounds(std::time::Duration::from_secs(5));
        bounds.ready_deadline = std::time::Duration::from_millis(200);
        let declared = LanguageServers::new([("rust".into(), vec![candidate])])
            .with_language_requirements(shipped_requirements())
            .in_workspace_root(workspace)
            .with_session_bounds(bounds)
            .with_session_pool_policy(warm(std::time::Duration::from_secs(60)));
        let pool = crate::LspSessionPool::new();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage, None, blobs)
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(declared)
            .with_session_pool(pool.clone());
        let artifact = ArtifactRef::new("fixture/warm-missing", "main").expect("artifact");
        let result = pipeline
            .ingest(&root, artifact, Snapshot::committed(1).unwrap())
            .await;
        let error = result.expect_err("server refuses");
        assert_eq!(error.missing_server_executable().is_some(), missing);
        let spawned = pool.spawned();
        let held = pool.warm();
        let alive_after_release: Vec<_> = spawned.iter().map(|(pid, _)| alive(*pid)).collect();
        pool.close_root(&root).await;
        assert_eq!(
            spawned.len(),
            1,
            "the ingest must acquire its session from this pool"
        );
        if missing {
            assert!(!alive_after_release[0], "discard left the server running");
            assert!(held.is_empty(), "failed server was retained: {held:?}");
        } else {
            assert_eq!(held.len(), 1, "ordinary failure lost its warm lease");
            assert_eq!(held[0].pids, vec![spawned[0].0]);
        }
    }

    async fn missing_tool_at(
        files: &[(&str, &str)],
        method: &'static str,
        at: &'static str,
    ) -> IngestError<<PdfiumDocLoader as DocLoader>::Error> {
        let mut candidate = quiescent_signal(Script::Missing(method, at).candidate());
        candidate.install_hint = Some("install-server".into());
        candidate.missing_executable_patterns = vec![crate::MissingExecutablePattern {
            prefix: "needed [".into(),
            suffix: "] missing".into(),
        }];
        let servers = LanguageServers::new([("rust".into(), vec![candidate])])
            .with_language_requirements(shipped_requirements());
        let artifact = ArtifactRef::new("fixture/missing-at", "main").expect("artifact");
        let (storage, result) = ingest_files_with_server(
            files,
            servers,
            session_bounds(std::time::Duration::from_secs(5)),
            &artifact,
        )
        .await;
        let error = result.expect_err("missing dependency refuses");
        let missing = error
            .missing_server_executable()
            .expect("structured missing dependency");
        assert_eq!(missing.install_hint.as_deref(), Some("install-server"));
        assert_eq!(missing.executable, "compiler-tool");
        assert!(matches!(
            Storage::get_artifact(&storage, &artifact).await,
            Err(StorageError::ArtifactNotFound(_))
        ));
        error
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn typescript_fields_link_their_owners_without_moving_value_edges() {
        let src = "export const LIMIT = 1;\nexport function read() { return LIMIT; }\nclass Item {}\nfunction make() { return new Item(); }\ninterface Shape {}\ninterface Packet<T> { readonly item?: Item | T; other: Item; own: Packet<T>; }\nclass Tile { shape: Shape; }\ntype Options = { both: Shape & Item };\ntype Pair = [left: Item, right: Shape];\n";
        for (lang, path) in [("typescript", "types.ts"), ("tsx", "types.tsx")] {
            let artifact = ArtifactRef::new("fixture/type-fields", "main").unwrap();
            let (storage, outcome) = ingest_files_with_server(
                &[(path, src)],
                crate::lsp::peer::named_server(lang, &[&calls(&[])]),
                session_bounds(std::time::Duration::from_secs(5)),
                &artifact,
            )
            .await;
            let report = outcome.unwrap();
            assert!(
                report.unresolved_imports.is_empty(),
                "{lang}: {:?}",
                report.unresolved_imports
            );
            let mut edges = storage.edges(hylla_model::EdgeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            });
            let mut references = Vec::new();
            while let Some(edge) = edges.next().await {
                let edge = edge.unwrap();
                if edge.relation_kind.as_deref() == Some("references") {
                    references.push(format!(
                        "{} -> {}",
                        edge.from.to_string().rsplit('/').next().unwrap(),
                        edge.to.to_string().rsplit('/').next().unwrap()
                    ));
                }
            }
            references.sort();
            assert_eq!(
                references,
                [
                    "Options -> Item",
                    "Options -> Shape",
                    "Packet -> Item",
                    "Pair -> Item",
                    "Pair -> Shape",
                    "Tile -> Shape",
                    "read -> LIMIT"
                ],
                "{lang}"
            );
        }
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_failed_field_definition_keeps_values_and_reaches_declared_bodies() {
        let logs = TempDir::new().unwrap();
        let log = utf8_root(&logs).join("requests.jsonl");
        let mut candidate = crate::lsp::peer::named_candidate(&[
            &calls(&[]),
            &crate::testing::request_log(&log),
            &crate::testing::refuse(
                "textDocument/definition",
                "bad: Broken",
                "needed [compiler-tool] missing",
            ),
        ]);
        candidate.missing_executable_patterns = vec![crate::MissingExecutablePattern {
            prefix: "needed [".into(),
            suffix: "] missing".into(),
        }];
        let servers = LanguageServers::new([("rust".into(), vec![candidate])])
            .with_language_requirements(shipped_requirements());
        let artifact = ArtifactRef::new("fixture/field-failure", "main").unwrap();
        let src = "pub fn work() {}\nuse external::absent;\nstruct Packet {\n    bad: Broken,\n}\nfn run() {\n    work();\n    absent();\n}\nmod z;\n";
        let (storage, outcome) = ingest_files_with_server(
            &[("lib.rs", src), ("z.rs", "pub fn target() {}")],
            servers,
            session_bounds(std::time::Duration::from_secs(5)),
            &artifact,
        )
        .await;
        let report = outcome.expect("a failed type lookup must not stop the session");
        let gaps: Vec<_> = report
            .unresolved_imports
            .iter()
            .map(|g| (g.name.as_str(), g.reason.as_deref()))
            .collect();
        assert_eq!(
            gaps,
            [
                ("Broken", Some("Field lookup failed: missing executable.")),
                ("absent", None)
            ]
        );
        let mut edges = storage.edges(hylla_model::EdgeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        });
        let mut references = Vec::new();
        while let Some(edge) = edges.next().await {
            let edge = edge.unwrap();
            if edge.relation_kind.as_deref() == Some("references") {
                references.push((edge.from.to_string(), edge.to.to_string()));
            }
        }
        assert!(
            references
                .iter()
                .any(|(from, to)| from.ends_with("/run") && to.ends_with("/work")),
            "{references:?}"
        );
        assert!(
            references
                .iter()
                // The peer locates the module at byte zero, inside target.
                .any(|(from, to)| from.ends_with("/z") && to.ends_with("/z.rs/target")),
            "{references:?}"
        );
        // Only the two value uses, field use and module declaration, not
        // readiness probes or the second hops at declaration names.
        let lines: Vec<_> = std::fs::read_to_string(log)
            .unwrap()
            .lines()
            .map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap())
            .filter(|entry| entry["method"] == "textDocument/definition")
            .filter_map(|entry| entry["position"]["line"].as_u64())
            .filter(|line| matches!(line, 3 | 6 | 7 | 9))
            .collect();
        assert_eq!(lines, [6, 7, 7, 3, 9]);
    }

    /// A dependency failure in imports cannot become a generic query error.
    #[tokio::test(flavor = "multi_thread")]
    async fn missing_tool_in_imports_keeps_typed_details() {
        let error = missing_tool_at(
            &[("lib.rs", PACKAGE_ONLY_LIB)],
            "textDocument/definition",
            "take(v)",
        )
        .await;
        assert!(matches!(
            error,
            IngestError::ImportEdges(ImportEdgeError::MissingExecutable(_))
        ));
    }

    /// A dependency failure in implements cannot become a generic query error.
    #[tokio::test(flavor = "multi_thread")]
    async fn missing_tool_in_implements_keeps_typed_details() {
        let lib = "pub trait Shape {\n    fn area(&self) -> i32;\n}\n\npub struct Square;\n\nimpl Shape for Square {\n    fn area(&self) -> i32 {\n        1\n    }\n}\n";
        let error = missing_tool_at(&[("lib.rs", lib)], "textDocument/implementation", "").await;
        assert!(matches!(
            error,
            IngestError::ImplementsEdges(ImplementsEdgeError::MissingExecutable(_))
        ));
    }

    /// A dependency failure in re-exports cannot become a generic query error.
    #[tokio::test(flavor = "multi_thread")]
    async fn missing_tool_in_re_exports_keeps_typed_details() {
        let error = missing_tool_at(
            &[
                (
                    "lib.rs",
                    "pub fn caller() -> i32 {\n    1\n}\n\nmod z;\npub use z::target;\n",
                ),
                ("z.rs", "pub fn target() -> i32 {\n    1\n}\n"),
            ],
            "textDocument/definition",
            "pub use",
        )
        .await;
        assert!(matches!(
            error,
            IngestError::ReExportEdges(ReExportError::MissingExecutable(_))
        ));
    }

    /// A dependency failure in declared bodies cannot become a generic query error.
    #[tokio::test(flavor = "multi_thread")]
    async fn missing_tool_in_declared_bodies_keeps_typed_details() {
        let error = missing_tool_at(
            &[
                ("lib.rs", "pub fn caller() -> i32 {\n    1\n}\n\nmod z;\n"),
                ("z.rs", "pub fn target() -> i32 {\n    1\n}\n"),
            ],
            "textDocument/definition",
            "mod z;",
        )
        .await;
        assert!(matches!(
            error,
            IngestError::DeclaredBodyEdges(DeclaredBodyError::MissingExecutable(_))
        ));
    }

    /// Ingests `files` under the scripted server, which withdraws its ready
    /// signal for good at the first `method` question asked on a line holding
    /// `at`; returns the refusal, and the server-not-ready it carries, after
    /// checking it names the file, the request, the signal, the bound and the
    /// command that raises it, and that nothing was published.
    async fn refused_not_ready_at(
        files: &[(&str, &str)],
        method: &str,
        at: &str,
    ) -> (
        IngestError<<PdfiumDocLoader as DocLoader>::Error>,
        crate::lsp::calls::ServerNotReady,
    ) {
        let artifact = ArtifactRef::new("github.com/me/withdrawn-mid-pass", "main").unwrap();
        let mut bounds = session_bounds(std::time::Duration::from_secs(30));
        bounds.query_deadline = std::time::Duration::from_millis(300);
        let (storage, outcome) = ingest_files_with_server(
            files,
            scripted_server(
                &[
                    "0".to_owned(),
                    String::new(),
                    "3600000".to_owned(),
                    method.to_owned(),
                    at.to_owned(),
                ],
                quiescent_signal,
            ),
            bounds,
            &artifact,
        )
        .await;
        let error = outcome.expect_err("the server never finishes its reload");
        let not_ready = match &error {
            IngestError::CallEdges(CallEdgeError::NotReady(n))
            | IngestError::ImportEdges(ImportEdgeError::NotReady(n))
            | IngestError::ImplementsEdges(ImplementsEdgeError::NotReady(n))
            | IngestError::DeclaredBodyEdges(DeclaredBodyError::NotReady(n))
            | IngestError::ReExportEdges(ReExportError::NotReady(n)) => (**n).clone(),
            other => panic!("expected a server-not-ready refusal, got {other:?}"),
        };
        assert_eq!(
            (
                not_ready.language.as_str(),
                not_ready.command.as_str(),
                not_ready.request.as_str(),
                not_ready.bound,
                not_ready.after
            ),
            (
                "rust",
                scripted_server_program().as_str(),
                format!("`{method}`").as_str(),
                "query_deadline_ms",
                std::time::Duration::from_millis(300)
            )
        );
        assert_eq!(
            not_ready.signal.as_deref(),
            Some(r#"`experimental/serverStatus` {"quiescent":true}"#)
        );
        assert!(not_ready.withdrawals >= 1, "{not_ready:?}");
        let told = error.to_string();
        for needle in [
            "lsp.session_bounds.query_deadline_ms = 300 ms",
            r#"hylla settings set lsp.session_bounds '{"query_deadline_ms": <ms>}'"#,
        ] {
            assert!(told.contains(needle), "missing {needle:?} in {told}");
        }
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "a refused ingest published the artifact"
        );
        (error, not_ready)
    }

    /// The imports pass refuses a server that stops being ready while it
    /// asks, by the same typed refusal the calls pass gives, never a generic
    /// query failure.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_imports_pass_refuses_a_server_not_ready_as_the_calls_pass_does() {
        let (error, not_ready) = refused_not_ready_at(
            &[("lib.rs", PACKAGE_ONLY_LIB)],
            "textDocument/definition",
            "take(v)",
        )
        .await;
        assert!(
            matches!(
                error,
                IngestError::ImportEdges(ImportEdgeError::NotReady(_))
            ),
            "{error:?}"
        );
        assert_eq!(not_ready.path, "lib.rs");
    }

    /// The implements pass refuses a server that stops being ready while it
    /// asks, by the one typed refusal.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_implements_pass_refuses_a_server_not_ready_as_the_calls_pass_does() {
        let lib = "pub trait Shape {\n    fn area(&self) -> i32;\n}\n\npub struct Square;\n\nimpl Shape for Square {\n    fn area(&self) -> i32 {\n        1\n    }\n}\n";
        let (error, not_ready) =
            refused_not_ready_at(&[("lib.rs", lib)], "textDocument/implementation", "").await;
        assert!(
            matches!(
                error,
                IngestError::ImplementsEdges(ImplementsEdgeError::NotReady(_))
            ),
            "{error:?}"
        );
        assert_eq!(not_ready.path, "lib.rs");
    }

    /// The re-export pass refuses a server that stops being ready while it
    /// asks, by the one typed refusal.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_re_export_pass_refuses_a_server_not_ready_as_the_calls_pass_does() {
        let (error, not_ready) = refused_not_ready_at(
            &[
                (
                    "lib.rs",
                    "pub fn caller() -> i32 {\n    1\n}\n\nmod z;\npub use z::target;\n",
                ),
                ("z.rs", "pub fn target() -> i32 {\n    1\n}\n"),
            ],
            "textDocument/definition",
            "pub use",
        )
        .await;
        assert!(
            matches!(
                error,
                IngestError::ReExportEdges(ReExportError::NotReady(_))
            ),
            "{error:?}"
        );
        assert_eq!(not_ready.path, "lib.rs");
    }

    /// The declared-body pass refuses a server that stops being ready while
    /// it asks, by the one typed refusal.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_declared_body_pass_refuses_a_server_not_ready_as_the_calls_pass_does() {
        let (error, not_ready) = refused_not_ready_at(
            &[
                ("lib.rs", "pub fn caller() -> i32 {\n    1\n}\n\nmod z;\n"),
                ("z.rs", "pub fn target() -> i32 {\n    1\n}\n"),
            ],
            "textDocument/definition",
            "mod z;",
        )
        .await;
        assert!(
            matches!(
                error,
                IngestError::DeclaredBodyEdges(DeclaredBodyError::NotReady(_))
            ),
            "{error:?}"
        );
        assert_eq!(not_ready.path, "lib.rs");
    }

    /// A crate one directory below the ingest root, ingested three times by one
    /// warm server. Unchanged bytes write no row. A change to `shapes.rs`
    /// restates its own rows. `lib.rs` depends on it through the calls into
    /// it the server finds, but no row holds a summary, so none is at stake
    /// and `lib.rs` keeps its rows.
    #[tokio::test(flavor = "multi_thread")]
    async fn unchanged_rows_are_kept_and_a_one_file_change_writes_only_what_depends_on_it() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        let lib = format!("{CALLS_LIB}\nmod extra;\n");
        let manifest = "[package]\nname = \"calls_fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n";
        let extra = "pub fn extra() -> i32 {\n    3\n}\n";
        let edited_shapes = CALLS_SHAPES.replace("side * side", "side * side * 1.0");
        let commit = |shapes: &str| {
            commit_files(
                &root,
                &[
                    ("rust/Cargo.toml", manifest),
                    ("rust/src/lib.rs", lib.as_str()),
                    ("rust/src/shapes.rs", shapes),
                    ("rust/src/extra.rs", extra),
                ],
            );
        };
        commit(CALLS_SHAPES);
        // The calls rust-analyzer finds between the crate's own units.
        let server = warm_rust_peer(&[&calls(&[
            ("total_area", "describe"),
            ("total_area", "area_sum"),
            ("describe", "area"),
        ])]);
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/unchanged", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let bounds = session_bounds(std::time::Duration::from_secs(60));
        let pool = crate::LspSessionPool::new();
        let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                server
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    // Kept warm across commits, as the shipped pool keeps it.
                    .with_session_pool_policy(warm(std::time::Duration::from_secs(60))),
            )
            .with_session_pool(pool.clone());
        let ingest = |at: i64| {
            let pipeline = &pipeline;
            let root = root.clone();
            let artifact = artifact.clone();
            async move {
                pipeline
                    .ingest(&root, artifact, Snapshot::committed(at).unwrap())
                    .await
                    .expect("ingest")
            }
        };
        // Every row ever written, closed history included, so a rewrite that
        // closed one window and opened an identical one is counted.
        let history = || async {
            let nodes = all_committed_rows(&storage, &scope).await;
            let mut edges = Vec::new();
            let mut rows = storage.edges(hylla_model::EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(hylla_model::SnapshotPredicate::AtOrAfter(
                    Snapshot::committed(0).expect("band zero"),
                )),
                ..Default::default()
            });
            while let Some(edge) = rows.next().await {
                edges.push(edge.expect("edge row"));
            }
            (nodes, edges)
        };
        let embedded = |report: &IngestReport| -> u64 {
            serde_json::to_value(&report.embedding).expect("report serializes")["embedded"]
                .as_u64()
                .unwrap_or(0)
        };

        let first = ingest(1).await;
        assert!(
            first.nodes_written > 0 && first.edges_written > 0,
            "{first:?}"
        );
        assert!(embedded(&first) > 0, "the first ingest embeds: {first:?}");
        let (nodes_before, edges_before) = history().await;

        // Unchanged bytes at a new snapshot: no row written, no window closed,
        // nothing embedded again, and the store holds exactly what it held.
        let second = ingest(2).await;
        assert_eq!(
            (
                second.nodes_written,
                second.edges_written,
                second.windows_closed
            ),
            (0, 0, 0),
            "{second:?}"
        );
        assert_eq!(embedded(&second), 0, "a kept node keeps its vector");
        assert_eq!(
            second.unchanged,
            crate::report::UnchangedReport {
                files: first.files_ingested,
                nodes: first.nodes_written,
                edges: first.edges_written,
            }
        );
        let (nodes_after, edges_after) = history().await;
        assert_eq!(
            nodes_after.len(),
            nodes_before.len(),
            "node rows were written"
        );
        assert_eq!(
            edges_after.len(),
            edges_before.len(),
            "edge rows were written"
        );
        // Still the whole graph at the new head: a kept row stays open.
        let open = node_rows(&storage, &scope, None).await;
        assert_eq!(
            open.len(),
            nodes_before
                .iter()
                .filter(|n| n.version.snapshot_end.is_none())
                .count()
        );

        // One file changed. Its rows are written, and the artifact's may be.
        // Every other row keeps the window it opened at snapshot 1, the rows
        // of the dependant `lib.rs` too: none of them holds a summary.
        commit(&edited_shapes);
        let third = ingest(3).await;
        // The pool counts starts even for a peer without a PID; one start proves reuse.
        assert_eq!(
            pool.starts(),
            1,
            "one warm server follows every head: no ingest started it over"
        );
        assert!(third.nodes_written > 0, "{third:?}");
        let open = node_rows(&storage, &scope, None).await;
        let rewritten: Vec<&Node> = open
            .iter()
            .filter(|n| n.version.snapshot_start == Snapshot::committed(3).unwrap())
            .collect();
        let under = |n: &Node, file: &str| {
            n.core.locator.as_ref().is_some_and(|l| l.file_path == file)
                || n.core.id.as_str().contains(file)
        };
        let stray: Vec<&str> = rewritten
            .iter()
            .filter(|n| {
                !under(n, "rust/src/shapes.rs") && n.core.id.as_str() != artifact.to_string()
            })
            .map(|n| n.core.id.as_str())
            .collect();
        assert!(
            stray.is_empty(),
            "rows outside the changed file were rewritten: {stray:?}"
        );
        assert_eq!(
            u64::try_from(rewritten.len()).expect("fits"),
            third.nodes_written,
            "the report counts exactly the rows the store opened"
        );
        for file in ["rust/src/extra.rs", "rust/src/lib.rs"] {
            let rows: Vec<&Node> = open
                .iter()
                .filter(|n| under(n, file) && !under(n, "rust/src/shapes.rs"))
                .collect();
            assert!(!rows.is_empty(), "{file} has rows");
            assert!(
                rows.iter()
                    .all(|n| n.version.snapshot_start == Snapshot::committed(1).unwrap()),
                "{file} holds no summary and no change, yet was rewritten"
            );
        }
        assert_eq!(third.unchanged.files, first.files_ingested - 1, "{third:?}");
    }

    /// Writes `summary` onto `id`'s open row the way enrichment does: one CAS
    /// write anchored on the row and its exact containment children.
    async fn summarize(storage: &SqliteStorage, scope: &Scope, id: &NodeId, summary: &str) {
        let node = storage.get_node(scope, id).await.expect("open row");
        let mut children = BTreeMap::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope.clone()),
            from: Some(id.clone()),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            let edge = edge.expect("edge row");
            if edge.edge_family != hylla_model::EdgeFamily::Contains {
                continue;
            }
            let child = storage.get_node(scope, &edge.to).await.expect("child row");
            children.insert(
                child.core.id.clone(),
                hylla_storage::traits::EnrichmentChildAnchor {
                    expected_snapshot_start: child.version.snapshot_start,
                    expected_content_hash: child.core.content_fingerprint(),
                    expected_prior_enrichment: child.enrichment.clone(),
                },
            );
        }
        drop(rows);
        let mut updated = node.clone();
        updated.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: summary.into(),
        });
        storage
            .apply_enrichment_submit(
                ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: Vec::new(),
                    nodes: vec![updated],
                    edges: Vec::new(),
                },
                hylla_storage::CasExpectation {
                    node_id: id.clone(),
                    expected_snapshot_start: node.version.snapshot_start,
                    intent: hylla_storage::CasIntent::EnrichmentSubmit {
                        expected_content_fingerprint: node.core.content_fingerprint(),
                        expected_prior_enrichment: node.enrichment.clone(),
                        children,
                        dependencies: BTreeMap::new(),
                    },
                },
                crate::testing::expected_vector(),
            )
            .await
            .expect("summary lands");
    }

    /// A crate inside the ingest root that belongs to no Cargo workspace refuses
    /// the whole ingest, end to end through the real `cargo` the shipped
    /// declaration runs: the refusal names the directory, cargo's own words and
    /// the `--ignore` that leaves it out, and nothing is published.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_crate_in_no_workspace_refuses_the_ingest_naming_it() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        let package = |name: &str| {
            format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n")
        };
        for (path, body) in [
            (
                "Cargo.toml",
                "[workspace]\nmembers = [\"crates/a\"]\n".to_owned(),
            ),
            ("crates/a/Cargo.toml", package("a")),
            (
                "crates/a/src/lib.rs",
                "pub fn a() -> i32 {\n    1\n}\n".to_owned(),
            ),
            ("fixtures/stray/Cargo.toml", package("stray")),
            (
                "fixtures/stray/src/lib.rs",
                "pub fn s() -> i32 {\n    2\n}\n".to_owned(),
            ),
        ] {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("dirs");
            std::fs::write(&path, body).expect("write fixture");
        }
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/stray", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let error = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                // The real `cargo locate-project` refuses `fixtures/stray`
                // before any server spawns, so no real server starts here.
                shipped_rust_declared(|candidate| candidate)
                    .in_workspace_root(workspace)
                    .with_session_bounds(session_bounds(std::time::Duration::from_secs(60)))
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("a crate in no workspace refuses the ingest");
        let IngestError::LanguageServerSession(LanguageServerSessionError::ProjectNotLocated {
            language,
            dirs,
            ..
        }) = &error
        else {
            panic!("expected the project refusal, got {error}");
        };
        let named: Vec<&str> = dirs.iter().map(|d| d.dir.as_str()).collect();
        assert_eq!((language.as_str(), named), ("rust", vec!["fixtures/stray"]));
        assert!(
            dirs[0].cause.contains("workspace"),
            "cargo's own words: {}",
            dirs[0].cause
        );
        assert!(
            error.to_string().contains("--ignore 'fixtures/stray/'"),
            "{error}"
        );
        assert!(
            matches!(
                Storage::get_artifact(&storage, &artifact).await,
                Err(StorageError::ArtifactNotFound(_))
            ),
            "a refused ingest published the artifact"
        );
    }

    /// The id of the unit `name` of the tree [`ingest_a_callee_edit`] reads.
    fn dependant_unit(artifact: &ArtifactRef, name: &str) -> NodeId {
        let file = match name {
            "f" => "a",
            "g" => "b",
            "k" => "c",
            _ => "d",
        };
        hylla_model::NodeIdBuilder::new(artifact)
            .segment(format!("rust/src/{file}.rs"))
            .segment(name)
            .build()
    }

    /// `f` and `k` call `g`, each from a file of its own; `lone` calls
    /// nothing. Ingests the tree at snapshot 1, summarises each unit of
    /// `summarised` as enrichment does, changes only `g`'s body and ingests
    /// again at snapshot 2: structural when `structural`, else with content
    /// vectors. Returns the store, the artifact and the second report.
    async fn ingest_a_callee_edit(
        structural: bool,
        summarised: &[&str],
        replay_after_summary_of: Option<&str>,
    ) -> (SqliteStorage, ArtifactRef, IngestReport) {
        let embedding = (!structural).then(crate::testing::content_embedding_runtime);
        ingest_a_callee_edit_under(embedding, summarised, replay_after_summary_of).await
    }

    /// [`ingest_a_callee_edit`] with content vectors from `embedding`, or
    /// structural when it is `None`.
    async fn ingest_a_callee_edit_under(
        embedding: Option<ContentEmbeddingRuntime>,
        summarised: &[&str],
        replay_after_summary_of: Option<&str>,
    ) -> (SqliteStorage, ArtifactRef, IngestReport) {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        let mut fixture = [
            (
                "rust/Cargo.toml",
                "[package]\nname = \"dependants\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
            ),
            (
                "rust/src/lib.rs",
                "pub mod a;\npub mod b;\npub mod c;\npub mod d;\n",
            ),
            (
                "rust/src/a.rs",
                "pub fn f() -> i32 {\n    crate::b::g()\n}\n",
            ),
            ("rust/src/b.rs", "pub fn g() -> i32 {\n    1\n}\n"),
            (
                "rust/src/c.rs",
                "pub fn k() -> i32 {\n    crate::b::g() + 1\n}\n",
            ),
            ("rust/src/d.rs", "pub fn lone() -> i32 {\n    7\n}\n"),
        ];
        commit_files(&root, &fixture);
        // The calls rust-analyzer finds: `f` and `k` call `g`.
        let server = shipped_rust_declared(|real| crate::lsp::detect::ServerCandidate {
            restart_on: real.restart_on,
            ..quiescent_signal(Script::Calls(&[("f", "g"), ("k", "g")]).candidate())
        });
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/dependants", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let bounds = session_bounds(std::time::Duration::from_secs(60));
        let pool = crate::LspSessionPool::new();
        let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                server
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    // Kept warm across commits, as the shipped pool keeps it.
                    .with_session_pool_policy(warm(std::time::Duration::from_secs(60))),
            )
            .with_session_pool(pool.clone());
        let pipeline = match embedding {
            None => pipeline.with_structural_only(),
            Some(runtime) => pipeline.with_content_embedding(runtime),
        };

        pipeline
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("first ingest");
        let calls: BTreeSet<(String, String)> =
            call_edges(&storage, &artifact).await.into_iter().collect();
        for caller in ["f", "k"] {
            assert!(
                calls.contains(&(caller.to_owned(), "g".to_owned())),
                "the fixture needs {caller} -> g: {calls:?}"
            );
        }
        for name in summarised {
            let summary = format!("{name} returns g");
            summarize(&storage, &scope, &dependant_unit(&artifact, name), &summary).await;
        }

        fixture[3].1 = "pub fn g() -> i32 {\n    2\n}\n";
        commit_files(&root, &fixture);
        let second = pipeline
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("second ingest");
        // The pool counts starts even for a peer without a PID; one start proves reuse.
        assert_eq!(
            pool.starts(),
            1,
            "the warm server follows the new head: the second ingest started none"
        );
        if let Some(name) = replay_after_summary_of {
            let summary = format!("{name} returns the new g");
            summarize(&storage, &scope, &dependant_unit(&artifact, name), &summary).await;
            let replayed = pipeline
                .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
                .await
                .expect("an exact retry of the finalized candidate replays it");
            assert_eq!(replayed.nodes_written, second.nodes_written, "{replayed:?}");
        }
        (storage, artifact, second)
    }

    /// The open rows the second ingest of [`ingest_a_callee_edit`] wrote, by
    /// id, and whether any open row lies outside `files`.
    async fn rows_written_again(
        storage: &SqliteStorage,
        scope: &Scope,
        files: &[&str],
    ) -> (Vec<String>, Vec<String>) {
        let again = Snapshot::committed(2).unwrap();
        let mut inside = Vec::new();
        let mut outside = Vec::new();
        for node in node_rows(storage, scope, None).await {
            if node.version.snapshot_start != again {
                continue;
            }
            let id = node.core.id.to_string();
            if files.iter().any(|file| id.contains(file)) {
                inside.push(id);
            } else {
                outside.push(id);
            }
        }
        (inside, outside)
    }

    /// The developer's ruling: a new row only where a summary is at stake.
    /// `g` changes and no byte of `f`, `k` or `lone` does. `f` held a
    /// summary that described the old `g`: it is written again with a new
    /// row and no summary, so the feed offers it again. `k` held none: it
    /// keeps its row and its call, and the feed offers it as before. Nothing
    /// outside the files of `g` and `f` is written, so nothing else is
    /// embedded again.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_summarised_dependant_is_restated_and_an_unsummarised_one_keeps_its_row() {
        let (storage, artifact, second) = ingest_a_callee_edit(false, &["f"], None).await;
        let scope = Scope::Artifact(artifact.clone());
        let unit = |name: &str| dependant_unit(&artifact, name);
        let at = |snapshot: i64| Snapshot::committed(snapshot).unwrap();

        let f = storage.get_node(&scope, &unit("f")).await.expect("f");
        assert_eq!(f.version.snapshot_start, at(2), "f's summary is at stake");
        assert_eq!(f.enrichment, None, "f's summary described the old g");
        let history = all_committed_rows(&storage, &scope).await;
        assert!(
            history.iter().any(|n| n.core.id == unit("f")
                && n.version.snapshot_end == Some(at(2))
                && n.enrichment.is_some()),
            "the summarised row closed at the change, summary and all"
        );
        let g = storage.get_node(&scope, &unit("g")).await.expect("g");
        assert_eq!(
            (g.version.snapshot_start, g.enrichment),
            (at(2), None),
            "g changed"
        );
        for name in ["k", "lone"] {
            let open = storage.get_node(&scope, &unit(name)).await.expect("open");
            assert_eq!(
                (open.version.snapshot_start, open.enrichment),
                (at(1), None),
                "`{name}` holds no summary: it keeps its row"
            );
        }
        let calls: BTreeSet<(String, String)> =
            call_edges(&storage, &artifact).await.into_iter().collect();
        assert_eq!(
            calls,
            [("f", "g"), ("k", "g")]
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
                .into(),
            "every call is still open"
        );
        let (inside, outside) =
            rows_written_again(&storage, &scope, &["rust/src/a.rs", "rust/src/b.rs"]).await;
        assert!(!inside.is_empty(), "the two files are written");
        assert!(outside.is_empty(), "written outside them: {outside:?}");
        assert!(
            second.unchanged.files >= 2,
            "c.rs and d.rs are kept: {second:?}"
        );
    }

    /// A structural re-ingest with no summary anywhere: `g`'s body changes,
    /// and only `g`'s file is written again. Its callers keep their rows and
    /// their calls.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_structural_re_ingest_of_a_body_edit_writes_only_the_edited_file() {
        let (storage, artifact, second) = ingest_a_callee_edit(true, &[], None).await;
        let scope = Scope::Artifact(artifact.clone());
        let at = |snapshot: i64| Snapshot::committed(snapshot).unwrap();
        for name in ["f", "k", "lone"] {
            let open = storage
                .get_node(&scope, &dependant_unit(&artifact, name))
                .await
                .expect("open");
            assert_eq!(open.version.snapshot_start, at(1), "`{name}` keeps its row");
        }
        let calls: BTreeSet<(String, String)> =
            call_edges(&storage, &artifact).await.into_iter().collect();
        assert_eq!(
            calls,
            [("f", "g"), ("k", "g")]
                .map(|(a, b)| (a.to_owned(), b.to_owned()))
                .into(),
            "every call is still open"
        );
        let (inside, outside) = rows_written_again(&storage, &scope, &["rust/src/b.rs"]).await;
        assert!(
            inside.contains(&dependant_unit(&artifact, "g").to_string()),
            "g is written: {inside:?}"
        );
        assert!(outside.is_empty(), "written outside b.rs: {outside:?}");
        assert!(second.unchanged.nodes > 0, "{second:?}");
    }

    /// The developer's words: "a node that doesn't change may have different
    /// edges per version". No byte changes between the ingests: only what the
    /// server answers for `k` does. `k` keeps its row and its call to `g`.
    /// The call it no longer makes closes, and nothing else of its file is
    /// written. A retry of that candidate replays it. When the call comes back,
    /// only that call opens.
    #[tokio::test(flavor = "multi_thread")]
    async fn an_unchanged_node_keeps_its_row_when_only_one_outbound_edge_changes() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        commit_files(
            &root,
            &[
                (
                    "rust/Cargo.toml",
                    "[package]\nname = \"edges\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
                ),
                ("rust/src/lib.rs", "pub mod b;\npub mod c;\npub mod d;\n"),
                ("rust/src/b.rs", "pub fn g() -> i32 {\n    1\n}\n"),
                (
                    "rust/src/c.rs",
                    "pub fn k() -> i32 {\n    crate::b::g() + crate::d::lone()\n}\n\npub fn sibling() -> i32 {\n    2\n}\n",
                ),
                ("rust/src/d.rs", "pub fn lone() -> i32 {\n    7\n}\n"),
            ],
        );
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/edges", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = vector_store(crate::testing::dimension()).await;
        let (_blobs, blob_dir) = blob_store();
        let blob_root = utf8_root(&blob_dir);
        let at = |snapshot: i64| Snapshot::committed(snapshot).unwrap();
        let unit = |file: &str, name: &str| {
            hylla_model::NodeIdBuilder::new(&artifact)
                .segment(format!("rust/src/{file}.rs"))
                .segment(name)
                .build()
        };
        // Each ingest asks a server of its own, so each may answer
        // differently for bytes that did not change.
        let ingest = |snapshot: i64, answer: &'static [(&'static str, &'static str)]| {
            let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(
                storage.clone(),
                None,
                FsBlobStore::new(blob_root.clone()),
            )
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                Script::Calls(answer)
                    .rust()
                    .in_workspace_root(workspace.clone())
                    .with_session_bounds(session_bounds(std::time::Duration::from_secs(60)))
                    // Closed at release: the next ingest starts its own.
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .with_structural_only();
            let root = root.clone();
            let artifact = artifact.clone();
            async move {
                pipeline
                    .ingest(&root, artifact, at(snapshot))
                    .await
                    .expect("ingest")
            }
        };
        // Every row ever written, closed history included.
        let history = || async {
            let nodes = all_committed_rows(&storage, &scope).await;
            let mut edges = Vec::new();
            let mut rows = storage.edges(hylla_model::EdgeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(hylla_model::SnapshotPredicate::AtOrAfter(
                    Snapshot::committed(0).expect("band zero"),
                )),
                ..Default::default()
            });
            while let Some(edge) = rows.next().await {
                edges.push(edge.expect("edge row"));
            }
            (nodes, edges)
        };
        let both: &'static [(&'static str, &'static str)] = &[("k", "g"), ("k", "lone")];
        let one: &'static [(&'static str, &'static str)] = &[("k", "g")];
        let k = unit("c", "k");
        let dropped = |edge: &hylla_model::Edge| edge.from == k && edge.to == unit("d", "lone");

        ingest(1, both).await;
        let (nodes_before, edges_before) = history().await;
        assert!(
            edges_before.iter().any(dropped)
                && edges_before
                    .iter()
                    .any(|e| e.from == k && e.to == unit("b", "g")),
            "the fixture needs k -> g and k -> lone: {edges_before:?}"
        );

        let second = ingest(2, one).await;
        for (file, name) in [("c", "k"), ("c", "sibling"), ("b", "g"), ("d", "lone")] {
            let open = storage
                .get_node(&scope, &unit(file, name))
                .await
                .expect("open");
            assert_eq!(open.version.snapshot_start, at(1), "`{name}` keeps its row");
        }
        let (nodes_after, edges_after) = history().await;
        assert_eq!(
            nodes_after.len(),
            nodes_before.len(),
            "a node row was written: {second:?}"
        );
        assert_eq!(second.nodes_written, 0, "{second:?}");
        assert_eq!(
            edges_after.len(),
            edges_before.len(),
            "the dropped call closes in place; no edge row is added"
        );
        assert_eq!(
            second.windows_closed, 1,
            "only the dropped call closes: {second:?}"
        );
        for edge in &edges_after {
            let expected = if dropped(edge) {
                hylla_model::SnapshotWindow::open(at(1))
                    .close(at(2))
                    .expect("forward")
            } else {
                hylla_model::SnapshotWindow::open(at(1))
            };
            assert_eq!(edge.version, expected, "{edge:?}");
        }

        let replayed = ingest(2, one).await;
        assert_eq!(
            replayed.nodes_written, 0,
            "a retry replays the candidate: {replayed:?}"
        );

        let third = ingest(3, both).await;
        assert_eq!(third.nodes_written, 0, "{third:?}");
        assert_eq!(third.windows_closed, 0, "{third:?}");
        let (nodes_last, edges_last) = history().await;
        assert_eq!(
            nodes_last.len(),
            nodes_before.len(),
            "a node row was written"
        );
        assert_eq!(
            edges_last.len(),
            edges_before.len() + 1,
            "only the call that came back opens"
        );
        let reopened: Vec<&hylla_model::Edge> = edges_last
            .iter()
            .filter(|e| dropped(e) && e.version.is_open())
            .collect();
        assert_eq!(reopened.len(), 1, "{edges_last:?}");
        assert_eq!(reopened[0].version.snapshot_start, at(3));
    }

    /// A retry of the finalized candidate after a summary landed in place on
    /// `k`, the caller whose row the first attempt kept, replays the
    /// candidate: it reads the first attempt's choice from the row's window,
    /// so it writes what that attempt wrote and its digest matches. `k`'s
    /// summary was grounded in the new `g` and stays.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_retry_after_a_summary_lands_on_a_kept_dependant_replays() {
        let (storage, artifact, _second) = ingest_a_callee_edit(false, &[], Some("k")).await;
        let scope = Scope::Artifact(artifact.clone());
        let k = storage
            .get_node(&scope, &dependant_unit(&artifact, "k"))
            .await
            .expect("k");
        assert_eq!(k.version.snapshot_start, Snapshot::committed(1).unwrap());
        assert_eq!(
            k.enrichment.map(|e| e.summary),
            Some("k returns the new g".to_owned()),
            "the summary written after the first attempt stays"
        );
    }

    /// The tree the own-bytes rows ingest: `lib.rs` declares `shared`,
    /// `user` in `a.rs` calls it, `caller` in `b.rs` calls `user`, and
    /// `lone` in `c.rs` calls nothing.
    const OWN_BYTES_TREE: [(&str, &str); 5] = [
        (
            "rust/Cargo.toml",
            "[package]\nname = \"own_bytes\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
        ),
        (
            "rust/src/lib.rs",
            "pub mod a;\npub mod b;\npub mod c;\n\npub fn shared() -> i32 {\n    1\n}\n",
        ),
        (
            "rust/src/a.rs",
            "pub fn user() -> i32 {\n    crate::shared()\n}\n",
        ),
        (
            "rust/src/b.rs",
            "pub fn caller() -> i32 {\n    crate::a::user()\n}\n",
        ),
        ("rust/src/c.rs", "pub fn lone() -> i32 {\n    7\n}\n"),
    ];

    /// The calls of [`OWN_BYTES_TREE`].
    const OWN_BYTES_CALLS: &[(&str, &str)] = &[("user", "shared"), ("caller", "user")];

    /// The functions of [`OWN_BYTES_TREE`]: (file, the text each starts
    /// with).
    const SHARED: (&str, &str) = ("rust/src/lib.rs", "pub fn shared");
    const USER: (&str, &str) = ("rust/src/a.rs", "pub fn user");
    const CALLER: (&str, &str) = ("rust/src/b.rs", "pub fn caller");
    const LONE: (&str, &str) = ("rust/src/c.rs", "pub fn lone");

    /// Ingests `tree` at snapshot 1 with `servers` kept warm, summarises
    /// each of the `units` (file, text inside it: the narrowest node holding
    /// its own text that holds that text), replaces the files `edits` name,
    /// and ingests again at snapshot 2 with the same servers. Every `declared`
    /// call between two units must be an edge after the first ingest.
    /// Returns the store, its scope, the artifact and each unit's open row
    /// after the first ingest, by the text that names it.
    async fn ingested_twice(
        servers: LanguageServers,
        mut tree: Vec<(&str, String)>,
        declared: &[(&str, &str)],
        units: &[(&str, &str)],
        edits: &[(&str, String)],
    ) -> (SqliteStorage, Scope, ArtifactRef, BTreeMap<String, Node>) {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        let commit = |tree: &[(&str, String)]| {
            let files: Vec<(&str, &str)> = tree.iter().map(|(p, b)| (*p, b.as_str())).collect();
            commit_files(&root, &files);
        };
        commit(&tree);
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/own-bytes", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let pipeline = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                servers
                    .in_workspace_root(workspace)
                    .with_session_bounds(session_bounds(std::time::Duration::from_secs(60)))
                    // Kept warm across commits, as the shipped pool keeps it.
                    .with_session_pool_policy(warm(std::time::Duration::from_secs(60))),
            )
            .with_session_pool(crate::LspSessionPool::new());
        pipeline
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("first ingest");
        let mut nodes = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            nodes.push(node.expect("node row"));
        }
        drop(rows);
        let mut first = BTreeMap::new();
        for (file, text) in units {
            let body = &tree
                .iter()
                .find(|(p, _)| p == file)
                .expect("a unit's file")
                .1;
            let from = body.find(*text).expect("a unit's text is in its file") as u64;
            let to = from + text.len() as u64;
            let unit = nodes
                .iter()
                .filter(|n| n.core.content.is_some())
                .filter(|n| n.core.kind.as_str() != crate::builder::code::INTERSTITIAL_KIND)
                .filter(|n| {
                    n.core.locator.as_ref().is_some_and(|l| {
                        l.file_path == *file && l.start_byte <= from && to <= l.end_byte
                    })
                })
                .min_by_key(|n| {
                    let l = n.core.locator.as_ref().expect("located");
                    l.end_byte - l.start_byte
                })
                .unwrap_or_else(|| panic!("no node of {file} holds {text:?}"));
            first.insert((*text).to_owned(), unit.clone());
        }
        let found: BTreeSet<(String, String)> =
            call_edges(&storage, &artifact).await.into_iter().collect();
        let is_unit = |name: &str| first.values().any(|unit| unit.core.name == name);
        for (from, to) in declared.iter().filter(|(f, t)| is_unit(f) && is_unit(t)) {
            assert!(
                found.contains(&((*from).to_owned(), (*to).to_owned())),
                "the fixture needs {from} -> {to}: {found:?}"
            );
        }
        for (text, unit) in &mut first {
            summarize(&storage, &scope, &unit.core.id, &format!("about {text}")).await;
            *unit = storage
                .get_node(&scope, &unit.core.id)
                .await
                .expect("open row");
        }

        for (path, body) in edits {
            let at = tree
                .iter()
                .position(|(p, _)| p == path)
                .expect("an edit names a file of the tree");
            tree[at].1.clone_from(body);
        }
        commit(&tree);
        pipeline
            .ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("second ingest");
        (storage, scope, artifact, first)
    }

    /// One re-ingest: a tree ingested and summarised, the files `edits`
    /// replace, and which units owe a new summary after the second ingest.
    /// A unit is (file, text inside it), as [`ingested_twice`] reads it.
    struct Reingest {
        case: &'static str,
        /// The scripted rust server answering `calls`, or no server for any
        /// language, so that no call is an edge.
        server: bool,
        calls: &'static [(&'static str, &'static str)],
        tree: Vec<(&'static str, String)>,
        edits: Vec<(&'static str, String)>,
        owed: Vec<(&'static str, &'static str)>,
        /// The units that keep their summaries; each row holds where its unit
        /// is now.
        kept: Vec<(&'static str, &'static str)>,
        /// The kept units whose rows are not written again at all.
        untouched: Vec<(&'static str, &'static str)>,
    }

    /// [`OWN_BYTES_TREE`] with the files `over` names replaced.
    fn own_bytes_tree(over: &[(&'static str, String)]) -> Vec<(&'static str, String)> {
        OWN_BYTES_TREE
            .iter()
            .map(|(path, body)| {
                let body = over
                    .iter()
                    .find(|(p, _)| p == path)
                    .map_or_else(|| (*body).to_owned(), |(_, b)| b.clone());
                (*path, body)
            })
            .collect()
    }

    /// Each way `row` restated a unit it should not have, or kept one it
    /// should not have.
    async fn reingest_wrong(row: Reingest) -> Vec<String> {
        let case = row.case;
        let servers = if row.server {
            warm_rust_peer(&[&calls(row.calls)])
        } else {
            crate::testing::serverless_languages()
        };
        let units: Vec<(&str, &str)> = row.owed.iter().chain(&row.kept).copied().collect();
        let (storage, scope, _, first) =
            ingested_twice(servers, row.tree.clone(), row.calls, &units, &row.edits).await;
        let text_of = |tree: &[(&str, String)], file: &str| -> String {
            tree.iter()
                .find(|(path, _)| *path == file)
                .map(|(_, body)| body.clone())
                .expect("a unit's file")
        };
        let mut wrong = Vec::new();
        for (file, text) in units {
            let was = &first[text];
            let now = storage.get_node(&scope, &was.core.id).await.ok();
            let summary = now
                .as_ref()
                .and_then(|n| n.enrichment.as_ref())
                .map(|e| e.summary.clone());
            if row.owed.contains(&(file, text)) {
                if summary.is_some() {
                    wrong.push(format!("{case}: {text:?} kept its summary"));
                }
                continue;
            }
            let Some(now) = now else {
                wrong.push(format!("{case}: {text:?} has no open row"));
                continue;
            };
            if summary != Some(format!("about {text}")) {
                wrong.push(format!("{case}: {text:?} lost its summary"));
            }
            let before = text_of(&row.tree, file);
            let after = row
                .edits
                .iter()
                .find(|(path, _)| *path == file)
                .map_or_else(|| before.clone(), |(_, body)| body.clone());
            let (old, new) = (
                before.find(text).expect("in the tree"),
                after.find(text).expect("in the edit"),
            );
            let lines = |body: &str, at: usize| body[..at].matches('\n').count();
            let (was_at, now_at) = (
                was.core.locator.as_ref().expect("located"),
                now.core.locator.as_ref().expect("located"),
            );
            let moved_bytes = new as u64 + was_at.start_byte - old as u64;
            let moved_lines = u32::try_from(
                lines(&after, new) + was_at.start_line as usize - lines(&before, old),
            )
            .expect("a small fixture");
            if (now_at.start_line, now_at.start_byte) != (moved_lines, moved_bytes) {
                wrong.push(format!(
                    "{case}: the store does not hold where {text:?} is now"
                ));
            }
            if row.untouched.contains(&(file, text))
                && now.version.snapshot_start != Snapshot::committed(1).unwrap()
            {
                wrong.push(format!(
                    "{case}: {text:?} depends on no byte that changed, yet its row was written"
                ));
            }
        }
        wrong
    }

    /// Each row's unit is stale by its own bytes, its leading block and what
    /// it depends on, not by its place or its file: a comment a blank line
    /// above an item moves it and restates nothing, a body or a doc above an
    /// attribute restates the item and each dependant, and a unit that
    /// depends on no changed byte keeps its row.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_unit_is_restated_by_its_own_bytes_and_what_it_depends_on() {
        let lib = OWN_BYTES_TREE[1].1;
        let documented = |doc: &str| {
            lib.replace(
                "pub fn shared",
                &format!("/// {doc}\n#[must_use]\npub fn shared"),
            )
        };
        let rows = [
            Reingest {
                case: "a comment above and below a depended-on function",
                server: true,
                calls: OWN_BYTES_CALLS,
                tree: own_bytes_tree(&[]),
                edits: vec![(
                    "rust/src/lib.rs",
                    format!("// a note\n{lib}// another note\n"),
                )],
                owed: vec![],
                kept: vec![SHARED, USER, CALLER, LONE],
                untouched: vec![USER, CALLER, LONE],
            },
            Reingest {
                case: "a depended-on function's body changed",
                server: true,
                calls: OWN_BYTES_CALLS,
                tree: own_bytes_tree(&[]),
                edits: vec![("rust/src/lib.rs", lib.replace("    1\n", "    2\n"))],
                owed: vec![SHARED, USER, CALLER],
                kept: vec![LONE],
                untouched: vec![LONE],
            },
            Reingest {
                case: "a comment a blank line above a function",
                server: true,
                calls: OWN_BYTES_CALLS,
                tree: own_bytes_tree(&[]),
                edits: vec![(
                    "rust/src/a.rs",
                    format!("// a note\n\n{}", OWN_BYTES_TREE[2].1),
                )],
                owed: vec![],
                kept: vec![SHARED, USER, CALLER, LONE],
                untouched: vec![CALLER, LONE],
            },
            Reingest {
                case: "the doc above a depended-on function's attribute edited",
                server: true,
                calls: OWN_BYTES_CALLS,
                tree: own_bytes_tree(&[("rust/src/lib.rs", documented("Old"))]),
                edits: vec![("rust/src/lib.rs", documented("New"))],
                owed: vec![SHARED, USER, CALLER],
                kept: vec![LONE],
                untouched: vec![LONE],
            },
        ];
        let mut wrong = Vec::new();
        for row in rows {
            wrong.extend(reingest_wrong(row).await);
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    const FETCH_BEFORE: &str =
        "pub const MAX_RETRIES: u32 = 3;\n\npub fn fetch() -> u32 {\n    MAX_RETRIES\n}";
    const FETCH_AFTER: &str =
        "pub const MAX_RETRIES: u32 = 5;\n\npub fn fetch() -> u32 {\n    MAX_RETRIES\n}";
    const LONE_FN: &str = "\n\npub fn lone() -> u32 {\n    7\n}\n";

    #[tokio::test(flavor = "multi_thread")]
    async fn a_same_file_reference_restates_the_reader_of_a_changed_constant() {
        const LIB: &str = "rust/src/lib.rs";
        let (storage, scope, _, first) = ingested_twice(
            warm_rust_peer(&[&calls(&[])]),
            vec![
                (OWN_BYTES_TREE[0].0, OWN_BYTES_TREE[0].1.to_owned()),
                (LIB, format!("{FETCH_BEFORE}{LONE_FN}")),
            ],
            &[],
            &[
                (LIB, "pub const MAX_RETRIES"),
                (LIB, "pub fn fetch"),
                (LIB, "pub fn lone"),
            ],
            &[(LIB, format!("{FETCH_AFTER}{LONE_FN}"))],
        )
        .await;
        let fetch = &first["pub fn fetch"].core.id;
        let mut edges = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        let mut references = Vec::new();
        while let Some(edge) = edges.next().await {
            let edge = edge.expect("edge row");
            if edge.from == *fetch && edge.relation_kind.as_deref() == Some("references") {
                references.push(edge.to);
            }
        }
        assert_eq!(references, [first["pub const MAX_RETRIES"].core.id.clone()]);
        let reader = storage.get_node(&scope, fetch).await.unwrap();
        assert!(reader.enrichment.is_none());
        let lone = storage
            .get_node(&scope, &first["pub fn lone"].core.id)
            .await
            .unwrap();
        assert_eq!(lone.enrichment.unwrap().summary, "about pub fn lone");
    }

    /// A use in the same file that no edge carries reaches nothing (card
    /// 7aee5793-16d3-4d8a-845d-aef9c115e398: the missing same-file edge): each row
    /// edits what a unit reads, names or holds, and that unit keeps its
    /// summary. An attribute or a decorator above a container is the
    /// container's own text, not that of a method a blank line below its
    /// header. The last rows must not spread either: a comment a blank line
    /// above the first item, an item whose name no other node spells, and a
    /// name another file spells.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_same_file_use_with_no_edge_is_not_restated() {
        const LIB: &str = "rust/src/lib.rs";
        let rust = |case,
                    server,
                    before: &str,
                    after: &str,
                    owed: Vec<(&'static str, &'static str)>,
                    kept: Vec<(&'static str, &'static str)>| {
            Reingest {
                case,
                server,
                calls: &[],
                tree: vec![
                    (OWN_BYTES_TREE[0].0, OWN_BYTES_TREE[0].1.to_owned()),
                    (LIB, format!("{before}{LONE_FN}")),
                ],
                edits: vec![(LIB, format!("{after}{LONE_FN}"))],
                owed,
                kept: kept.into_iter().chain([(LIB, "pub fn lone")]).collect(),
                untouched: vec![],
            }
        };
        let other = |case, file: &'static str, before: &str, after: &str, kept| Reingest {
            case,
            server: false,
            calls: &[],
            tree: vec![(file, before.to_owned())],
            edits: vec![(file, after.to_owned())],
            owed: vec![],
            kept,
            untouched: vec![],
        };
        let rows = [
            // Without a server, spelling the constant alone gives no edge.
            rust(
                "a const changed and a same-file fn that reads it without a server",
                false,
                FETCH_BEFORE,
                FETCH_AFTER,
                vec![(LIB, "pub const MAX_RETRIES")],
                vec![(LIB, "pub fn fetch")],
            ),
            // No edge carries a macro expansion (card 7aee5793-16d3-4d8a-845d-aef9c115e398).
            rust(
                "a macro_rules body changed and a same-file fn that expands it",
                true,
                "macro_rules! double {\n    ($x:expr) => {\n        $x * 2\n    };\n}\n\npub fn twice() -> u32 {\n    double!(4)\n}",
                "macro_rules! double {\n    ($x:expr) => {\n        $x * 3\n    };\n}\n\npub fn twice() -> u32 {\n    double!(4)\n}",
                vec![],
                vec![(LIB, "pub fn twice")],
            ),
            // No edge carries an import's use (card 7aee5793-16d3-4d8a-845d-aef9c115e398).
            rust(
                "an import swapped and a same-file field that names it",
                true,
                "use std::sync::Mutex;\n\npub struct Db {\n    lock: Mutex<u32>,\n}",
                "use parking_lot::Mutex;\n\npub struct Db {\n    lock: Mutex<u32>,\n}",
                vec![],
                vec![(LIB, "lock: Mutex")],
            ),
            // No server placed the call, so no edge carries it (card 7aee5793-16d3-4d8a-845d-aef9c115e398).
            rust(
                "a callee's body changed, no server declared for the language",
                false,
                "pub fn helper() -> u32 {\n    1\n}\n\npub fn caller() -> u32 {\n    helper() + 1\n}",
                "pub fn helper() -> u32 {\n    2\n}\n\npub fn caller() -> u32 {\n    helper() + 1\n}",
                vec![(LIB, "pub fn helper")],
                vec![(LIB, "helper() + 1")],
            ),
            // The attribute is the impl's own text, not its method's: the
            // method sits a blank line below the header.
            rust(
                "an attribute added above an impl",
                true,
                "pub trait Store {\n    fn get(&self) -> u32;\n}\n\npub struct Db;\n\nimpl Store for Db {\n\n    fn get(&self) -> u32 {\n        1\n    }\n}",
                "pub trait Store {\n    fn get(&self) -> u32;\n}\n\npub struct Db;\n\n#[async_trait]\nimpl Store for Db {\n\n    fn get(&self) -> u32 {\n        1\n    }\n}",
                vec![],
                vec![(LIB, "        1\n")],
            ),
            // No edge carries a same-file type use (card 7aee5793-16d3-4d8a-845d-aef9c115e398).
            other(
                "an interface changed and a same-file function that takes it",
                "m.ts",
                "export interface Opts {\n  retries: number;\n}\n\nexport function run(o: Opts): number {\n  return o.retries;\n}\n\nexport function lone(): number {\n  return 7;\n}\n",
                "export interface Opts {\n  retries: number;\n  timeout: number;\n}\n\nexport function run(o: Opts): number {\n  return o.retries;\n}\n\nexport function lone(): number {\n  return 7;\n}\n",
                vec![("m.ts", "function run"), ("m.ts", "function lone")],
            ),
            // No edge carries a module variable read (card 7aee5793-16d3-4d8a-845d-aef9c115e398).
            other(
                "a module variable changed and a same-file function that reads it",
                "m.py",
                "RETRIES = 3\n\n\ndef fetch():\n    return RETRIES\n\n\ndef lone():\n    return 7\n",
                "RETRIES = 5\n\n\ndef fetch():\n    return RETRIES\n\n\ndef lone():\n    return 7\n",
                vec![("m.py", "def fetch"), ("m.py", "def lone")],
            ),
            // The decorated class's text is its own, not that of a method a
            // blank line below its header. Adding a decorator would wrap the
            // class in a new node, which gives what it holds new ids.
            other(
                "a decorator above a class edited",
                "m.py",
                "@dataclass\nclass Point:\n    x: int = 0\n\n    def norm(self):\n        return self.x\n\n\ndef lone():\n    return 7\n",
                "@dataclass(frozen=True)\nclass Point:\n    x: int = 0\n\n    def norm(self):\n        return self.x\n\n\ndef lone():\n    return 7\n",
                vec![("m.py", "def norm"), ("m.py", "def lone")],
            ),
            Reingest {
                case: "a comment at the top of a file, a blank line below it",
                server: true,
                calls: OWN_BYTES_CALLS,
                tree: own_bytes_tree(&[]),
                edits: vec![(
                    "rust/src/lib.rs",
                    format!(
                        "// Licence: shared, user and caller.\n\n{}",
                        OWN_BYTES_TREE[1].1
                    ),
                )],
                owed: vec![],
                kept: vec![SHARED, USER, CALLER, LONE],
                untouched: vec![USER, CALLER, LONE],
            },
            Reingest {
                case: "an item whose name no other node of its file spells",
                server: true,
                calls: OWN_BYTES_CALLS,
                tree: own_bytes_tree(&[(
                    "rust/src/lib.rs",
                    format!(
                        "{}\npub fn steady() -> i32 {{\n    3\n}}\n",
                        OWN_BYTES_TREE[1].1
                    ),
                )]),
                edits: vec![(
                    "rust/src/lib.rs",
                    format!(
                        "{}\npub fn steady() -> i32 {{\n    3\n}}\n",
                        OWN_BYTES_TREE[1].1.replace("    1\n", "    2\n")
                    ),
                )],
                owed: vec![SHARED, USER, CALLER],
                kept: vec![("rust/src/lib.rs", "pub fn steady"), LONE],
                untouched: vec![LONE],
            },
            Reingest {
                case: "a name another file spells, no edge between them",
                server: false,
                calls: &[],
                tree: vec![
                    (OWN_BYTES_TREE[0].0, OWN_BYTES_TREE[0].1.to_owned()),
                    (
                        LIB,
                        "pub mod b;\n\npub fn helper() -> u32 {\n    1\n}\n".to_owned(),
                    ),
                    (
                        "rust/src/b.rs",
                        "pub fn reader() -> u32 {\n    crate::helper()\n}\n".to_owned(),
                    ),
                ],
                edits: vec![(
                    LIB,
                    "pub mod b;\n\npub fn helper() -> u32 {\n    2\n}\n".to_owned(),
                )],
                owed: vec![(LIB, "pub fn helper")],
                kept: vec![("rust/src/b.rs", "pub fn reader")],
                untouched: vec![("rust/src/b.rs", "pub fn reader")],
            },
        ];
        let mut wrong = Vec::new();
        for row in rows {
            wrong.extend(reingest_wrong(row).await);
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// `use serde_json::to_string` becomes `use toml::to_string` above an
    /// unchanged `save`, a blank line between: the function it calls lies
    /// outside the graph (an ignored `vendor` folder), and now in another
    /// file. A call out of the graph is not a summary input, so `save` keeps
    /// its summary; its row holds the new external calls all the same,
    /// because the keep step compares whole rows. `lone` is untouched. The
    /// calls pass sets each node's external calls before the carry-over
    /// reads them.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_changed_external_callee_rewrites_its_caller_s_row_and_keeps_its_summary() {
        let lib = |krate: &str| {
            format!(
                "pub mod c;\n\nuse {krate}::to_string;\n\npub fn save() -> String {{\n    to_string()\n}}\n"
            )
        };
        let vendored =
            |name: &str| format!("pub fn {name}() -> String {{\n    String::new()\n}}\n");
        let tree: Vec<(&str, String)> = vec![
            ("rust/Cargo.toml", OWN_BYTES_TREE[0].1.to_owned()),
            (".gitignore", "rust/vendor/\n".to_owned()),
            ("rust/src/lib.rs", lib("serde_json")),
            ("rust/src/c.rs", OWN_BYTES_TREE[4].1.to_owned()),
            ("rust/vendor/serde_json.rs", vendored("to_string")),
            ("rust/vendor/toml.rs", vendored("to_text")),
        ];
        let (storage, scope, _, first) = ingested_twice(
            warm_rust_peer(&[&calls(&[("save", "to_string")])]),
            tree,
            &[("save", "to_string")],
            &[("rust/src/lib.rs", "pub fn save"), LONE],
            &[
                ("rust/src/lib.rs", lib("toml")),
                ("rust/vendor/serde_json.rs", vendored("to_text")),
                ("rust/vendor/toml.rs", vendored("to_string")),
            ],
        )
        .await;
        let called: Vec<&str> = first["pub fn save"]
            .core
            .external_calls
            .iter()
            .map(|call| call.path.as_str())
            .collect();
        assert!(
            called.iter().any(|path| path.ends_with("serde_json.rs")),
            "the fixture needs save to call out of the graph: {called:?}"
        );
        let at = |snapshot: i64| Snapshot::committed(snapshot).unwrap();
        let save = storage
            .get_node(&scope, &first["pub fn save"].core.id)
            .await
            .expect("open row");
        assert!(
            save.core
                .external_calls
                .iter()
                .any(|call| call.path.ends_with("toml.rs")),
            "{:?}",
            save.core.external_calls
        );
        assert_eq!(
            save.version.snapshot_start,
            at(2),
            "save's row holds its new external calls"
        );
        assert_eq!(
            save.enrichment.map(|e| e.summary),
            Some("about pub fn save".to_owned()),
            "a call out of the graph is not a summary input"
        );
        let lone = storage
            .get_node(&scope, &first["pub fn lone"].core.id)
            .await
            .expect("open row");
        assert_eq!(
            lone.version.snapshot_start,
            at(1),
            "nothing lone needs changed"
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn call_hierarchy_builds_calls_edges_between_declared_units() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        std::fs::create_dir_all(root.join("rust/src")).expect("src dir");
        for (path, body) in [
            (
                "rust/Cargo.toml",
                "[package]\nname = \"calls_fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
            ),
            ("rust/src/lib.rs", CALLS_LIB),
            ("rust/src/shapes.rs", CALLS_SHAPES),
        ] {
            std::fs::write(root.join(path), body).expect("write fixture");
        }
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/calls", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let mut bounds = session_bounds(std::time::Duration::from_secs(60));
        bounds.ready_deadline = std::time::Duration::from_secs(120);
        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::content_embedding_runtime())
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                rust_analyzer()
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest with rust-analyzer");

        let scope = Scope::Artifact(artifact);
        let mut nodes = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            nodes.push(node.expect("node row"));
        }
        let mut edges = Vec::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            edges.push(edge.expect("edge row"));
        }
        let id = |file: &str, name: &str| {
            let hits: Vec<&Node> = nodes
                .iter()
                .filter(|n| {
                    n.core.name == name
                        && n.core.locator.as_ref().is_some_and(|l| l.file_path == file)
                })
                .collect();
            assert_eq!(hits.len(), 1, "one `{name}` in {file}: {hits:?}");
            hits[0].core.id.clone()
        };
        let mut calls: Vec<(String, String)> = edges
            .iter()
            .filter(|e| e.relation_kind.as_deref() == Some("calls"))
            .map(|e| {
                assert_eq!(e.edge_family, hylla_model::EdgeFamily::DependsOn);
                assert_eq!(e.algo_provenance, LSP_CALLS_PROVENANCE);
                (e.from.to_string(), e.to.to_string())
            })
            .collect();
        calls.sort();
        let mut expected = vec![
            (
                id("rust/src/lib.rs", "total_area").to_string(),
                id("rust/src/shapes.rs", "area_sum").to_string(),
            ),
            (
                id("rust/src/lib.rs", "total_area").to_string(),
                id("rust/src/lib.rs", "describe").to_string(),
            ),
            (
                id("rust/src/lib.rs", "describe").to_string(),
                nodes
                    .iter()
                    .find(|n| {
                        n.core.name == "area" && n.core.kind.ends_with("function_signature_item")
                    })
                    .expect("trait method node")
                    .core
                    .id
                    .to_string(),
            ),
        ];
        expected.sort();
        assert_eq!(calls, expected);
        for absent in ["trim", "len", "iter", "sum", "map"] {
            assert!(
                !nodes.iter().any(|n| n.core.name == absent),
                "a node was minted for std callee `{absent}`"
            );
        }

        // The std callees are data on their caller, read back from the store.
        let unit = |file: &str, name: &str| {
            nodes
                .iter()
                .find(|n| n.core.id == id(file, name))
                .expect("unit node")
        };
        let external = |file: &str, name: &str| -> std::collections::BTreeSet<String> {
            unit(file, name)
                .core
                .external_calls
                .iter()
                .map(|c| c.name.clone())
                .collect()
        };
        assert_eq!(
            external("rust/src/lib.rs", "trimmed_len"),
            ["len".to_owned(), "trim".to_owned()].into()
        );
        assert_eq!(
            external("rust/src/lib.rs", "drain"),
            ["take".to_owned()].into()
        );
        let area_sum = external("rust/src/shapes.rs", "area_sum");
        for std_callee in ["iter", "map", "sum"] {
            assert!(area_sum.contains(std_callee), "{std_callee}: {area_sum:?}");
        }
        assert!(external("rust/src/lib.rs", "describe").is_empty());
        assert!(external("rust/src/lib.rs", "total_area").is_empty());
        for call in &unit("rust/src/lib.rs", "trimmed_len").core.external_calls {
            assert!(
                Utf8Path::new(&call.path).is_absolute(),
                "a std callee's declaration lies outside the ingested tree: {call:?}"
            );
        }
    }

    /// A function whose body calls a helper throughout, split by a declared
    /// size: EVERY piece holding a call gets the `calls` edge, not just the
    /// head the server was queried at. Pieces that depended on nothing would
    /// compute dependency level 0 and never re-summarise when the callee
    /// changed.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_split_unit_gets_calls_edges_on_every_piece_that_holds_a_call() {
        let calls_per_line: String = (0..12)
            .map(|i| format!("    total += area_sum(&[{i}.0]);\n"))
            .collect();
        let lib = format!(
            "mod shapes;\n\nuse shapes::area_sum;\n\npub fn wide() -> f64 {{\n    let mut total = 0.0;\n{calls_per_line}    total\n}}\n"
        );
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        for (path, body) in [
            (
                "Cargo.toml",
                "[package]\nname = \"split_calls\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"
                    .to_owned(),
            ),
            ("src/lib.rs", lib),
            ("src/shapes.rs", CALLS_SHAPES.to_owned()),
        ] {
            std::fs::write(root.join(path), body).expect("write fixture");
        }
        // The call rust-analyzer finds, at each of its sites in `wide`.
        let server = crate::lsp::peer::named_server("rust", &[&calls(&[("wide", "area_sum")])]);
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/split-calls", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let bounds = session_bounds(std::time::Duration::from_secs(60));
        // Small enough that the body becomes several pieces, each holding calls.
        let runtime = crate::testing::split_content_embedding_runtime(90);
        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(runtime)
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                server
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");

        let scope = Scope::Artifact(artifact);
        let mut nodes = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            nodes.push(node.expect("node row"));
        }
        let mut edges = Vec::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            edges.push(edge.expect("edge row"));
        }

        let pieces: Vec<&Node> = nodes
            .iter()
            .filter(|n| {
                n.core.name == "wide"
                    && n.core
                        .locator
                        .as_ref()
                        .is_some_and(|l| l.file_path == "src/lib.rs")
            })
            .collect();
        assert!(
            pieces.len() >= 3,
            "the fixture must split into several pieces: {:?}",
            pieces
                .iter()
                .map(|n| n.core.id.as_str())
                .collect::<Vec<_>>()
        );
        let area_sum = nodes
            .iter()
            .find(|n| {
                n.core.name == "area_sum"
                    && n.core
                        .locator
                        .as_ref()
                        .is_some_and(|l| l.file_path == "src/shapes.rs")
            })
            .expect("callee node")
            .core
            .id
            .clone();
        let callers: std::collections::BTreeSet<&str> = edges
            .iter()
            .filter(|e| e.relation_kind.as_deref() == Some("calls") && e.to == area_sum)
            .map(|e| e.from.as_str())
            .collect();
        assert!(
            callers.len() >= 2,
            "only {callers:?} call area_sum; the pieces below the head depend on nothing"
        );
        for caller in &callers {
            let piece = pieces
                .iter()
                .find(|n| n.core.id.as_str() == *caller)
                .unwrap_or_else(|| panic!("{caller} is not a piece of wide"));
            let locator = piece.core.locator.as_ref().expect("piece has a locator");
            let bytes = std::fs::read(root.join("src/lib.rs")).expect("fixture bytes");
            let span = &bytes[locator.start_byte as usize..locator.end_byte as usize];
            assert!(
                std::str::from_utf8(span)
                    .expect("utf8")
                    .contains("area_sum"),
                "{caller} carries a call edge but no call in its own bytes"
            );
        }
    }

    /// Every piece inherits the unit's NAME, so a piece whose bytes merely
    /// mention that name is not a declaration to ask a server about. Here a
    /// later piece calls a DIFFERENT `wide` declared in another file: asked at
    /// that use, the server answers about the other `wide`, whose own callees
    /// are sited in that other file — and an edge built from that answer is one
    /// the piece does not make. A wrong edge mis-levels a node and
    /// re-summarises the wrong thing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_piece_naming_a_symbol_it_does_not_declare_builds_no_call_edge() {
        let padding: String = (0..12).map(|_| "    total += 1.0;\n".to_owned()).collect();
        let lib = format!(
            "mod shapes;\n\nuse shapes::area_sum;\n\npub fn narrow() -> f64 {{\n    area_sum(&[1.0])\n}}\n\npub fn wide() -> f64 {{\n    let mut total = 0.0;\n{padding}    total += shapes::wide(2.0);\n    total\n}}\n"
        );
        let shapes = format!(
            "{CALLS_SHAPES}\npub fn wide(value: f64) -> f64 {{\n    area_sum(&[value])\n}}\n"
        );
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        for (path, body) in [
            (
                "Cargo.toml",
                "[package]\nname = \"homonym_calls\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"
                    .to_owned(),
            ),
            ("src/lib.rs", lib),
            ("src/shapes.rs", shapes),
        ] {
            std::fs::write(root.join(path), body).expect("write fixture");
        }
        // What rust-analyzer answers: the use `shapes::wide` resolves to the
        // `wide` of shapes.rs, which `wide` of lib.rs calls and which calls
        // `area_sum` in its own file; `narrow` calls `area_sum` too.
        let server = crate::lsp::peer::named_server(
            "rust",
            &[
                &resolves(&[("shapes::wide(", "src/shapes.rs#wide")]),
                &calls(&[
                    ("narrow", "area_sum"),
                    ("src/lib.rs#wide", "src/shapes.rs#wide"),
                    ("src/shapes.rs#wide", "area_sum"),
                ]),
            ],
        );
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/homonym-calls", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let bounds = session_bounds(std::time::Duration::from_secs(60));
        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::split_content_embedding_runtime(90))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                server
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");

        let scope = Scope::Artifact(artifact);
        let mut nodes = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            nodes.push(node.expect("node row"));
        }
        let mut edges = Vec::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            edges.push(edge.expect("edge row"));
        }

        let in_file = |file: &str, name: &str| -> Vec<NodeId> {
            nodes
                .iter()
                .filter(|n| {
                    n.core.name == name
                        && n.core.locator.as_ref().is_some_and(|l| l.file_path == file)
                })
                .map(|n| n.core.id.clone())
                .collect()
        };
        let pieces = in_file("src/lib.rs", "wide");
        assert!(
            pieces.len() >= 3,
            "the fixture must split into several pieces: {pieces:?}"
        );
        let only = |file: &str, name: &str| -> NodeId {
            let hits = in_file(file, name);
            assert_eq!(hits.len(), 1, "one `{name}` in {file}: {hits:?}");
            hits[0].clone()
        };
        let callees_of_pieces = |to: &NodeId| -> Vec<&str> {
            edges
                .iter()
                .filter(|e| {
                    e.relation_kind.as_deref() == Some("calls")
                        && &e.to == to
                        && pieces.contains(&e.from)
                })
                .map(|e| e.from.as_str())
                .collect()
        };

        // A green assertion on the real edge alone would pass on an
        // implementation that emits both.
        let real = callees_of_pieces(&only("src/shapes.rs", "wide"));
        assert!(
            !real.is_empty(),
            "the call the fixture really makes is missing; pieces: {pieces:?}"
        );
        let fabricated = callees_of_pieces(&only("src/shapes.rs", "area_sum"));
        assert!(
            fabricated.is_empty(),
            "{fabricated:?} carry a `calls` edge to area_sum, which no piece of lib.rs `wide` calls"
        );
    }

    /// A unit and the unit NESTED inside it are cut INDEPENDENTLY, so the outer
    /// piece holding a call can be narrower than the inner piece holding the
    /// same call. The call is the inner one's, which only the containment
    /// relation can say — width reads the outer piece as innermost and leaves
    /// the inner one depending on nothing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_call_in_a_nested_piece_narrower_than_no_outer_piece_is_the_nested_one_s() {
        // Uneven line lengths and several call sites: both tilings are greedy
        // over the SAME lines, so a run of equal-length lines keeps them in
        // lockstep and no single site would discriminate.
        let body: String = (0..15)
            .map(|i| match i % 3 {
                0 => format!("        let a{i} = area_sum(&[seed]);\n"),
                1 => format!("        let b{i} = seed + {i}.0;\n"),
                _ => format!("        let c{i} = seed * {i}.0 + 1.0 + 2.0 + 3.0 + 4.0;\n"),
            })
            .collect();
        let lib = format!(
            "mod shapes;\n\nuse shapes::area_sum;\n\npub fn wide() -> f64 {{\n    let mut total = 0.0;\n    total += 1.0;\n    fn inner() -> f64 {{\n        let seed = 2.0;\n{body}        seed\n    }}\n    total + inner()\n}}\n"
        );
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        for (path, text) in [
            (
                "Cargo.toml",
                "[package]\nname = \"nested_calls\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n"
                    .to_owned(),
            ),
            ("src/lib.rs", lib),
            ("src/shapes.rs", CALLS_SHAPES.to_owned()),
        ] {
            std::fs::write(root.join(path), text).expect("write fixture");
        }
        // The calls rust-analyzer finds: `wide` calls `inner`, and each call
        // to `area_sum` is `inner`'s.
        let server = crate::lsp::peer::named_server(
            "rust",
            &[&calls(&[("wide", "inner"), ("inner", "area_sum")])],
        );
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/nested-calls", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let bounds = session_bounds(std::time::Duration::from_secs(60));
        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::split_content_embedding_runtime(90))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                server
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");

        let scope = Scope::Artifact(artifact);
        let mut nodes = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            nodes.push(node.expect("node row"));
        }
        let mut edges = Vec::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            edges.push(edge.expect("edge row"));
        }

        let in_lib = |name: &str| -> Vec<&Node> {
            nodes
                .iter()
                .filter(|n| {
                    n.core.name == name
                        && n.core
                            .locator
                            .as_ref()
                            .is_some_and(|l| l.file_path == "src/lib.rs")
                })
                .collect()
        };
        let outer: Vec<&Node> = in_lib("wide");
        let inner = in_lib("inner");
        assert!(outer.len() >= 2 && inner.len() >= 2, "both must split");

        let source = std::fs::read_to_string(root.join("src/lib.rs")).expect("fixture bytes");
        let sites: Vec<u64> = source
            .match_indices("area_sum(&[seed])")
            .map(|(at, _)| u64::try_from(at).expect("fits"))
            .collect();
        assert!(sites.len() > 3, "several call sites: {sites:?}");
        let width_at = |pieces: &[&Node], site: u64| -> Option<u64> {
            pieces.iter().find_map(|p| {
                let l = p.core.locator.as_ref().expect("a piece has a locator");
                (l.start_byte..l.end_byte)
                    .contains(&site)
                    .then(|| l.end_byte - l.start_byte)
            })
        };
        // The precondition the fix exists for, asserted rather than assumed: at
        // a site where the outer piece is no narrower, width answers correctly
        // too and proves nothing.
        assert!(
            sites.iter().any(|site| {
                matches!(
                    (width_at(&outer, *site), width_at(&inner, *site)),
                    (Some(out), Some(within)) if out < within
                )
            }),
            "no site has an outer piece narrower than its inner one, so this discriminates \
             nothing: outer {:?}, inner {:?}",
            sites
                .iter()
                .map(|s| width_at(&outer, *s))
                .collect::<Vec<_>>(),
            sites
                .iter()
                .map(|s| width_at(&inner, *s))
                .collect::<Vec<_>>()
        );

        let area_sum = nodes
            .iter()
            .find(|n| {
                n.core.name == "area_sum"
                    && n.core
                        .locator
                        .as_ref()
                        .is_some_and(|l| l.file_path == "src/shapes.rs")
            })
            .expect("callee node");
        use std::collections::HashSet;
        let outer_ids: HashSet<&str> = outer.iter().map(|n| n.core.id.as_str()).collect();
        let inner_ids: HashSet<&str> = inner.iter().map(|n| n.core.id.as_str()).collect();
        let callers: HashSet<&str> = edges
            .iter()
            .filter(|e| e.relation_kind.as_deref() == Some("calls") && e.to == area_sum.core.id)
            .map(|e| e.from.as_str())
            .collect();
        assert!(!callers.is_empty(), "the fixture's calls are missing");
        assert!(
            callers.is_subset(&inner_ids),
            "every call sits in the nested unit's bytes, so every one is its: {callers:?} \
             against outer {outer_ids:?}"
        );

        // `area_sum` is an IMPORTED name, so the imports pass resolves the same
        // sites by the same containment. Asserted here because no other
        // executed ingest reads that pass's depth: flattening it leaves every
        // other test green.
        let importers: HashSet<&str> = edges
            .iter()
            .filter(|e| e.relation_kind.as_deref() == Some("imports") && e.to == area_sum.core.id)
            .map(|e| e.from.as_str())
            .collect();
        assert!(
            !importers.is_empty(),
            "the fixture's uses of the imported name are missing"
        );
        assert!(
            importers.is_subset(&inner_ids),
            "every use of the imported name sits in the nested unit's bytes: {importers:?} \
             against outer {outer_ids:?}"
        );
    }

    /// A class declared INSIDE a split function implements an interface: the
    /// `implements` edge leaves the class, never the function piece around it.
    /// A class is a container, so it never splits and its span crosses the
    /// function's cuts; the function piece holding its name is then narrower
    /// than the class, so only containment says which is innermost. Width hands
    /// the interface dependency to the function and leaves the class depending
    /// on nothing.
    ///
    /// TypeScript, because rust-analyzer reports no implementation declared
    /// inside a function body, so a Rust fixture would not hold this placement
    /// on the real server.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_nested_type_straddling_a_cut_implements_from_its_own_node() {
        let class = |n: usize| -> String {
            let fields: String = (0..6)
                .map(|i| format!("    field{i}: number = seed + {i};\n"))
                .collect();
            format!(
                "  const pad{n} = seed * 1 + 2 + 3 + 4 + 5 + 6 + 7 + 8 + 9 + 10 + 11 + 12 + 13;\n  class Tile{n} implements Shape {{\n{fields}    area(): number {{\n      return this.field0;\n    }}\n  }}\n  total += new Tile{n}().area() + pad{n};\n"
            )
        };
        let body: String = (0..3).map(class).collect();
        let lib = format!(
            "import {{ Shape }} from \"./shapes\";\n\nexport function wide(seed: number): number {{\n  let total = 0;\n{body}  return total;\n}}\n"
        );
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        for (path, text) in [
            (
                "tsconfig.json",
                "{\n  \"compilerOptions\": { \"strict\": true, \"target\": \"es2022\" },\n  \"include\": [\"src\"]\n}\n"
                    .to_owned(),
            ),
            (
                "src/shapes.ts",
                "export interface Shape {\n  area(): number;\n}\n".to_owned(),
            ),
            ("src/lib.ts", lib),
        ] {
            std::fs::write(root.join(path), text).expect("write fixture");
        }
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/nested-implements", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let bounds = session_bounds(std::time::Duration::from_secs(60));
        // What the TypeScript server answers: each class inside `wide`
        // implements `Shape`.
        let server = crate::lsp::peer::named_server(
            "typescript",
            &[&implementations(&[
                ("Shape", "Tile0"),
                ("Shape", "Tile1"),
                ("Shape", "Tile2"),
            ])],
        );
        IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::split_content_embedding_runtime(90))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                server
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");

        let scope = Scope::Artifact(artifact);
        let mut nodes = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            nodes.push(node.expect("node row"));
        }
        let mut edges = Vec::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            edges.push(edge.expect("edge row"));
        }

        let in_file = |file: &str, name: &str| -> Vec<&Node> {
            nodes
                .iter()
                .filter(|n| {
                    n.core.name == name
                        && n.core.locator.as_ref().is_some_and(|l| l.file_path == file)
                })
                .collect()
        };
        let outer = in_file("src/lib.ts", "wide");
        assert!(outer.len() >= 2, "the outer function must split");
        let source = std::fs::read_to_string(root.join("src/lib.ts")).expect("fixture bytes");
        let width_at = |pieces: &[&Node], byte: u64| -> Option<u64> {
            pieces.iter().find_map(|p| {
                let l = p.core.locator.as_ref().expect("a node here has a locator");
                (l.start_byte..l.end_byte)
                    .contains(&byte)
                    .then(|| l.end_byte - l.start_byte)
            })
        };
        let tiles: Vec<(String, Vec<&Node>, u64)> = (0..3)
            .map(|n| {
                let name = format!("Tile{n}");
                let header = format!("class {name} implements");
                let at = source.find(&header).expect("header in the fixture") + "class ".len();
                let nodes = in_file("src/lib.ts", &name);
                assert!(!nodes.is_empty(), "{name} has no node");
                (name, nodes, u64::try_from(at).expect("fits"))
            })
            .collect();
        // Asserted, not assumed: where the outer piece is no narrower, width
        // picks the type too and this proves nothing.
        assert!(
            tiles.iter().any(|(_, own, at)| matches!(
                (width_at(&outer, *at), width_at(own, *at)),
                (Some(out), Some(within)) if out < within
            )),
            "no class name sits in an outer piece narrower than its own node: {:?}",
            tiles
                .iter()
                .map(|(name, own, at)| (name, width_at(&outer, *at), width_at(own, *at)))
                .collect::<Vec<_>>()
        );

        let shape = in_file("src/shapes.ts", "Shape");
        let [shape] = shape.as_slice() else {
            panic!("one interface `Shape`: {shape:?}");
        };
        let implementors: std::collections::HashSet<&str> = edges
            .iter()
            .filter(|e| e.relation_kind.as_deref() == Some("implements") && e.to == shape.core.id)
            .map(|e| e.from.as_str())
            .collect();
        let outer_ids: std::collections::HashSet<&str> =
            outer.iter().map(|n| n.core.id.as_str()).collect();
        assert!(
            implementors.is_disjoint(&outer_ids),
            "a function piece implements `Shape`: {implementors:?}"
        );
        for (name, own, _) in &tiles {
            assert!(
                own.iter()
                    .any(|n| implementors.contains(n.core.id.as_str())),
                "{name} implements `Shape` in the fixture, but no node of it carries the edge: \
                 {implementors:?}"
            );
        }
    }

    /// The TypeScript server names a dynamically imported module by its file
    /// path, inside the workspace the server was opened at. That workspace is
    /// per run and per machine, so the call recorded on the caller must name the
    /// module relative to the artifact root: two ingests of the same bytes
    /// under two different workspace bases store the same calls.
    #[tokio::test(flavor = "multi_thread")]
    async fn external_calls_name_in_tree_callees_relative_to_the_artifact_root() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        std::fs::create_dir_all(root.join("src")).expect("src dir");
        for (path, text) in [
            (
                "tsconfig.json",
                "{\n  \"compilerOptions\": { \"strict\": true, \"target\": \"es2022\", \"module\": \"esnext\", \"moduleResolution\": \"bundler\", \"resolveJsonModule\": true },\n  \"include\": [\"src\"]\n}\n",
            ),
            ("src/data.json", "{ \"answer\": 42 }\n"),
            (
                "src/load.ts",
                "export function load(): Promise<unknown> {\n  return import(\"./data.json\").then((m) => m.default);\n}\n",
            ),
        ] {
            std::fs::write(root.join(path), text).expect("write fixture");
        }
        let artifact = ArtifactRef::new("github.com/me/external-calls", "main").unwrap();
        let mut runs = Vec::new();
        for _ in 0..2 {
            let (_ws, workspace) = workspace_base();
            let storage = vector_store(crate::testing::dimension()).await;
            let (blobs, _bd) = blob_store();
            let mut bounds = session_bounds(std::time::Duration::from_secs(60));
            bounds.ready_deadline = std::time::Duration::from_secs(120);
            crate::testing::assert_in_real_server_group();
            let tsc = LanguageServers::new([(
                "typescript".to_owned(),
                vec![crate::lsp::detect::ServerCandidate::new(
                    "tsc",
                    vec!["--lsp".to_owned(), "--stdio".to_owned()],
                )],
            )])
            .with_language_requirements(shipped_requirements());
            IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
                .with_language_servers(crate::testing::serverless_languages())
                .with_content_embedding(crate::testing::content_embedding_runtime())
                .with_embedding_units(crate::testing::shipped_embedding_units())
                .with_language_servers(
                    tsc.in_workspace_root(workspace.clone())
                        .with_session_bounds(bounds)
                        .with_session_pool_policy(warm(std::time::Duration::ZERO)),
                )
                .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
                .await
                .expect("ingest with the TypeScript server");
            let mut calls: BTreeMap<String, String> = BTreeMap::new();
            let mut rows = storage.nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            });
            while let Some(node) = rows.next().await {
                let node = node.expect("node row");
                if !node.core.external_calls.is_empty() {
                    calls.insert(
                        node.core.id.to_string(),
                        serde_json::to_string(&node.core.external_calls).expect("serialize"),
                    );
                }
            }
            runs.push((workspace, calls));
        }
        assert!(
            runs[0]
                .1
                .values()
                .any(|stored| stored.contains("src/data.json")),
            "the dynamic import is recorded as a call, or this proves nothing: {:?}",
            runs[0].1
        );
        assert_eq!(
            runs[0].1, runs[1].1,
            "two workspace bases, one tree: the stored calls must be identical"
        );
        for (workspace, calls) in &runs {
            for (id, stored) in calls {
                assert!(
                    !stored.contains(workspace.as_str()) && !stored.contains(root.as_str()),
                    "{id} stores a machine path: {stored}"
                );
            }
        }
    }

    /// Ingests a Go module under real gopls declared as a fresh install
    /// declares it, except that its ready signal reads as `mode`, while gopls
    /// sends another `window/showMessage` straight after its load.
    async fn ingest_go_saying_more_after_load(
        mode: hylla_settings::LspReadyMode,
        bounds: crate::SessionBounds,
        artifact: &ArtifactRef,
    ) -> (
        SqliteStorage,
        Result<IngestReport, IngestError<<PdfiumDocLoader as DocLoader>::Error>>,
    ) {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        for (path, text) in [
            ("go.mod", "module example.com/shapes\n\ngo 1.22\n"),
            (
                "shapes.go",
                "package shapes\n\nfunc Area(side int) int {\n\treturn side * side\n}\n\nfunc Total(sides []int) int {\n\tsum := 0\n\tfor _, s := range sides {\n\t\tsum += Area(s)\n\t}\n\treturn sum\n}\n",
            ),
        ] {
            std::fs::write(root.join(path), text).expect("write fixture");
        }
        crate::testing::assert_in_real_server_group();
        let shipped = hylla_settings::shipped_lsp_declarations().expect("shipped seed parses");
        let go = shipped
            .iter()
            .find(|d| d.language() == "go")
            .expect("go ships a server");
        let mut declared = go.candidates()[0].clone();
        assert_eq!(
            declared.ready_signals.len(),
            1,
            "gopls ships one ready signal: {declared:?}"
        );
        declared.ready_signals[0].mode = mode;
        // The scripted server relays real gopls untouched, and sends one more
        // `window/showMessage` right after gopls's own "Finished loading
        // packages.": what gopls does when it has anything else to say.
        declared.args = vec![
            "relay".to_owned(),
            "--when".to_owned(),
            "Finished loading packages.".to_owned(),
            "--say".to_owned(),
            serde_json::json!([{
                "method": "window/showMessage",
                "params": {"type": 3, "message": "Something else entirely."},
            }])
            .to_string(),
            "--".to_owned(),
            declared.command.clone(),
        ];
        declared.command = scripted_server_program();
        let servers = LanguageServers::new([("go".to_owned(), vec![as_declared(&declared)])])
            .with_root_markers([(
                "go".to_owned(),
                go.root_markers().unwrap_or_default().to_vec(),
            )])
            .with_language_requirements(shipped_requirements());
        let (_ws, workspace) = workspace_base();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let outcome = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::split_content_embedding_runtime(4096))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                servers
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .with_call_ignore(CallIgnore::new(&["go.mod"]).expect("pattern"))
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await;
        (storage, outcome)
    }

    /// gopls says "Finished loading packages." once, and may say something
    /// else on the same method straight after. Its shipped signal is `once`,
    /// so the later message withdraws nothing: the ingest answers and its
    /// calls join.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_once_signal_holds_through_a_later_gopls_message() {
        let artifact = ArtifactRef::new("github.com/me/go-says-more", "main").unwrap();
        let mut bounds = session_bounds(std::time::Duration::from_secs(60));
        bounds.ready_deadline = std::time::Duration::from_secs(60);
        bounds.query_deadline = std::time::Duration::from_secs(20);
        let (storage, outcome) =
            ingest_go_saying_more_after_load(hylla_settings::LspReadyMode::Once, bounds, &artifact)
                .await;
        let report = outcome.expect("a `once` signal is met by gopls's load message");
        assert_eq!(report.files_ingested, 1, "shapes.go: {report:?}");
        assert_eq!(
            call_edges(&storage, &artifact).await,
            [("Total".to_owned(), "Area".to_owned())]
        );
    }

    /// gopls's shipped load signal, read as `mode`.
    fn gopls_load_signal(mode: crate::lsp::detect::ReadyMode) -> crate::lsp::detect::ReadySignal {
        let shipped = hylla_settings::shipped_lsp_declarations().expect("shipped seed parses");
        let go = shipped
            .iter()
            .find(|d| d.language() == "go")
            .expect("go ships a server");
        let signal = &go.candidates()[0].ready_signals[0];
        crate::lsp::detect::ReadySignal {
            method: signal.method.clone(),
            when: signal.when.clone(),
            mode,
        }
    }

    /// The server sends gopls's load message, then something else on the same
    /// method, as gopls may. Read as `latest`, the later message withdraws the
    /// signal: every answer is held until a bound runs out, and the refusal
    /// names the signal. The control: read as `once`, the same two messages
    /// let the ingest answer and its call join.
    /// [`a_once_signal_holds_through_a_later_gopls_message`] proves that real
    /// gopls sends the message the signal matches.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_latest_signal_is_withdrawn_by_a_later_message() {
        let notes = crate::testing::after_load(&[
            (
                "window/showMessage",
                serde_json::json!({"type": 3, "message": "Finished loading packages."}),
            ),
            (
                "window/showMessage",
                serde_json::json!({"type": 3, "message": "Something else entirely."}),
            ),
        ]);
        for latest in [false, true] {
            let mode = if latest {
                crate::lsp::detect::ReadyMode::Latest
            } else {
                crate::lsp::detect::ReadyMode::Once
            };
            let servers = scripted_server(
                &[["0".to_owned(), String::new()].as_slice(), &notes].concat(),
                |candidate| crate::lsp::detect::ServerCandidate {
                    ready_signals: vec![gopls_load_signal(mode)],
                    ..candidate
                },
            );
            let artifact = ArtifactRef::new("github.com/me/says-more-after-load", "main").unwrap();
            let mut bounds = session_bounds(std::time::Duration::from_secs(30));
            bounds.ready_deadline = std::time::Duration::from_millis(300);
            bounds.query_deadline = std::time::Duration::from_secs(1);
            let (storage, outcome) = ingest_with_loading_server(servers, bounds, &artifact).await;
            if !latest {
                outcome.expect("a `once` signal is met by the load message");
                assert_eq!(
                    call_edges(&storage, &artifact).await,
                    [("caller".to_owned(), "callee".to_owned())]
                );
                continue;
            }
            let error = outcome.expect_err("a `latest` signal is un-met by the later message");
            assert!(
                matches!(
                    error,
                    IngestError::CallEdges(CallEdgeError::TimedOut(_) | CallEdgeError::NotReady(_))
                ),
                "{error:?}"
            );
            assert!(
                error.to_string().contains("window/showMessage"),
                "the refusal does not name the signal: {error}"
            );
            assert!(
                matches!(
                    Storage::get_artifact(&storage, &artifact).await,
                    Err(StorageError::ArtifactNotFound(_))
                ),
                "a refused ingest published the artifact"
            );
        }
    }

    /// A Go ingest names Go in the report as never asked for `implements`,
    /// because its shipped rules class no declaration implementable. Zero
    /// `implements` edges alone cannot tell that from a server that found
    /// nothing; the report line, and the server never asked, are what do.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_served_language_never_asked_for_implements_is_named_in_the_report() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        for (path, text) in [
            ("go.mod", "module example.com/shapes\n\ngo 1.22\n"),
            (
                "shapes.go",
                "package shapes\n\nfunc Area(side int) int {\n\treturn side * side\n}\n\nfunc Total(sides []int) int {\n\tsum := 0\n\tfor _, s := range sides {\n\t\tsum += Area(s)\n\t}\n\treturn sum\n}\n",
            ),
        ] {
            std::fs::write(root.join(path), text).expect("write fixture");
        }
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/go-implements-gap", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let bounds = session_bounds(std::time::Duration::from_secs(60));
        // The call gopls finds: `Total` calls `Area`.
        let log_dir = TempDir::new().expect("log tempdir");
        let log = utf8_root(&log_dir).join("requests.jsonl");
        let server = crate::lsp::peer::named_server(
            "go",
            &[
                &calls(&[("Total", "Area")]),
                &crate::testing::request_log(&log),
            ],
        );
        let report = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::split_content_embedding_runtime(4096))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                server
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .with_call_ignore(CallIgnore::new(&["go.mod"]).expect("pattern"))
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");

        assert_eq!(report.files_ingested, 1, "shapes.go: {report:?}");
        assert_eq!(
            report.implements_gaps,
            [crate::report::ImplementsGap {
                language: "go".to_owned(),
                reason: crate::report::ImplementsGapReason::NothingDeclaredImplementable,
            }],
            "{report:?}"
        );

        let mut implements = Vec::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            let edge = edge.expect("edge row");
            if edge.relation_kind.as_deref() == Some("implements") {
                implements.push(edge);
            }
        }
        assert!(
            implements.is_empty(),
            "Go is never asked, so no implements edge can exist: {implements:?}"
        );
        let asked = std::fs::read_to_string(&log).expect("the request log");
        assert!(
            asked.contains("\"textDocument/prepareCallHierarchy\""),
            "the log holds the calls pass's questions:\n{asked}"
        );
        assert!(
            !asked.contains("\"textDocument/implementation\""),
            "Go was asked for implementations:\n{asked}"
        );
    }

    /// Go with types ingests under gopls, and its calls join. A Go type is a
    /// `unit` yet names no callable, and gopls REFUSES a call hierarchy on one
    /// ("Square is not a function") instead of answering it empty, so asking
    /// about every unit failed the whole ingest. Only the declared
    /// call-hierarchy kinds are asked.
    #[tokio::test(flavor = "multi_thread")]
    async fn go_types_are_not_asked_for_calls_and_calls_still_join() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        for (path, text) in [
            ("go.mod", "module example.com/shapes\n\ngo 1.22\n"),
            (
                "shapes.go",
                "package shapes\n\ntype Shape interface {\n\tArea() int\n}\n\n\
                 type Square struct{ Side int }\n\n\
                 func (s Square) Area() int {\n\treturn s.Side * s.Side\n}\n\n\
                 func Double(n int) int {\n\treturn n * 2\n}\n\n\
                 func Total(shapes []Shape) int {\n\tsum := 0\n\tfor _, s := range shapes {\n\t\tsum += s.Area()\n\t}\n\treturn Double(sum)\n}\n",
            ),
        ] {
            std::fs::write(root.join(path), text).expect("write fixture");
        }
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/go-typed-calls", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let mut bounds = session_bounds(std::time::Duration::from_secs(60));
        bounds.ready_deadline = std::time::Duration::from_secs(120);
        crate::testing::assert_in_real_server_group();
        let gopls = LanguageServers::new([(
            "go".to_owned(),
            vec![crate::lsp::detect::ServerCandidate::new(
                "gopls",
                Vec::new(),
            )],
        )])
        .with_language_requirements(shipped_requirements());
        let report = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_content_embedding(crate::testing::split_content_embedding_runtime(4096))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_language_servers(
                gopls
                    .in_workspace_root(workspace)
                    .with_session_bounds(bounds)
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .with_call_ignore(CallIgnore::new(&["go.mod"]).expect("pattern"))
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("Go with types ingests under gopls");
        assert_eq!(report.files_ingested, 1, "shapes.go: {report:?}");

        let scope = Scope::Artifact(artifact);
        let mut nodes = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            nodes.push(node.expect("node row"));
        }
        let id = |name: &str, kind: &str| {
            let hits: Vec<&Node> = nodes
                .iter()
                .filter(|n| n.core.name == name && n.core.kind == kind)
                .collect();
            assert_eq!(hits.len(), 1, "one {kind} `{name}`: {hits:?}");
            hits[0].core.id.to_string()
        };
        id("Shape", "code.type_declaration");
        id("Square", "code.type_declaration");
        let mut calls = Vec::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            let edge = edge.expect("edge row");
            if edge.relation_kind.as_deref() == Some("calls") {
                calls.push((edge.from.to_string(), edge.to.to_string()));
            }
        }
        calls.sort();
        let total = id("Total", "code.function_declaration");
        let mut expected = vec![
            (total.clone(), id("Double", "code.function_declaration")),
            (total, id("Area", "code.method_elem")),
        ];
        expected.sort();
        assert_eq!(calls, expected);
    }

    /// A served language that declares no call-hierarchy kind refuses before
    /// any write: asking about nothing would publish a graph with every call
    /// edge silently missing.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_served_language_declaring_no_call_hierarchy_kind_refuses() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        for (path, text) in [
            ("go.mod", "module example.com/shapes\n\ngo 1.22\n"),
            (
                "shapes.go",
                "package shapes\n\nfunc Double(n int) int {\n\treturn n * 2\n}\n",
            ),
        ] {
            std::fs::write(root.join(path), text).expect("write fixture");
        }
        let units = EmbeddingUnits::new(
            hylla_settings::shipped_unit_rules()
                .expect("shipped seed parses")
                .into_iter()
                .map(|rules| {
                    if rules.language() == "go" {
                        rules.with_call_hierarchy([])
                    } else {
                        rules
                    }
                }),
        )
        .expect("one declaration per language");
        let (_ws, workspace) = workspace_base();
        let artifact = ArtifactRef::new("github.com/me/go-no-call-kinds", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let server = Script::Ready.servers("go");
        let err = IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
            .with_language_servers(crate::testing::serverless_languages())
            .with_structural_only()
            .with_embedding_units(units)
            .with_language_servers(
                server
                    .in_workspace_root(workspace)
                    .with_session_bounds(session_bounds(std::time::Duration::from_secs(60)))
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
            )
            .with_call_ignore(CallIgnore::new(&["go.mod"]).expect("pattern"))
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect_err("no declared call-hierarchy kind refuses");
        assert!(
            matches!(
                &err,
                IngestError::CallEdges(CallEdgeError::NoCallHierarchyKinds { language })
                    if language == "go"
            ),
            "{err}"
        );
        assert_untouched(&storage, &artifact).await;
    }

    /// Everything a refused ingest could have written, read back: no node, no
    /// artifact row, no checkpoint.
    async fn assert_untouched(storage: &SqliteStorage, artifact: &ArtifactRef) {
        let nodes: Vec<_> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .collect()
            .await;
        assert!(
            nodes.is_empty(),
            "a refused ingest wrote {} nodes",
            nodes.len()
        );
        assert!(matches!(
            Storage::get_artifact(storage, artifact).await,
            Err(StorageError::ArtifactNotFound(_))
        ));
        assert!(
            Storage::ingest_checkpoint(storage, artifact)
                .await
                .expect("checkpoint read")
                .is_none()
        );
    }

    fn repo_with(files: &[(&str, &str)]) -> TempDir {
        let dir = TempDir::new().expect("tempdir");
        for (path, body) in files {
            let path = dir.path().join(path);
            std::fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
            std::fs::write(path, body).expect("write");
        }
        dir
    }

    async fn node_paths(storage: &SqliteStorage, artifact: &ArtifactRef) -> BTreeSet<String> {
        storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .filter_map(|node| async move {
                node.expect("node")
                    .core
                    .locator
                    .map(|l| l.file_path.to_string())
            })
            .collect()
            .await
    }

    /// A paged document with no reader refuses the whole ingest before any
    /// write.
    #[tokio::test]
    async fn an_unsupported_file_refuses_the_whole_ingest_before_any_write() {
        let repo = repo_with(&[("lib.rs", "fn f() {}\n"), ("book.epub", "")]);
        let artifact = ArtifactRef::new("github.com/me/book", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let err = embedding_pipeline(storage, blobs)
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect_err("an .epub file has no parse route");
        let IngestError::Unparseable(refusal) = &err else {
            panic!("expected Unparseable, got {err:?}");
        };
        assert_eq!(refusal.formats.len(), 1);
        assert_eq!(refusal.formats[0].files, [Utf8PathBuf::from("book.epub")]);
        let text = err.to_string();
        for part in ["book.epub", ".epub", "Not supported", "ignore"] {
            assert!(text.contains(part), "{part:?} missing from {text}");
        }
        assert_untouched(&observer, &artifact).await;
    }

    /// The shipped language declaration with Rust needing no server, so the
    /// declared half of a repo can ingest here with no server installed.
    fn shipped_languages_serverless_rust() -> LanguageServers {
        let mut requirements =
            hylla_settings::shipped_language_requirements().expect("shipped seed parses");
        requirements.insert("rust".to_owned(), false);
        LanguageServers::default().with_language_requirements(requirements)
    }

    /// Declared code and prose beside a code-looking file bage has no
    /// grammar for.
    const UNPARSED_CODE_REPO: &[(&str, &str)] = &[
        ("lib.rs", "pub fn f() -> u32 {\n    1\n}\n"),
        ("README.md", "# Mixed\n\nSome code.\n"),
        ("src/Main.java", "class Main { void run() {} }\n"),
    ];

    /// With the file bage has no grammar for ignored, the declared half of
    /// the repo ingests and nothing else lands.
    #[tokio::test]
    async fn the_parsed_half_of_the_same_repo_ingests() {
        let repo = repo_with(UNPARSED_CODE_REPO);
        let artifact = ArtifactRef::new("github.com/me/unparsed-code-ignored", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        embedding_pipeline(storage, blobs)
            .with_language_servers(shipped_languages_serverless_rust())
            .with_call_ignore(CallIgnore::new(&["*.java"]).expect("patterns"))
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("Rust and Markdown are declared");
        let paths = node_paths(&observer, &artifact).await;
        assert_eq!(
            paths,
            BTreeSet::from(["README.md".to_owned(), "lib.rs".to_owned()])
        );
    }

    /// With no language declared at all, nothing says which code is
    /// supported, so the code refuses before any write and the refusal says
    /// how to restore the shipped declarations.
    #[tokio::test]
    async fn an_empty_language_declaration_refuses_code_before_any_write() {
        let repo = repo_with(&[
            ("lib.rs", "pub fn f() -> u32 {\n    1\n}\n"),
            ("README.md", "# Doc\n\nProse.\n"),
        ]);
        let artifact = ArtifactRef::new("github.com/me/no-languages", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let err = embedding_pipeline(storage, blobs)
            .with_language_servers(LanguageServers::default())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect_err("no code language is declared");
        let IngestError::UnsupportedLanguage(refusal) = &err else {
            panic!("expected UnsupportedLanguage, got {err:?}");
        };
        assert_eq!(refusal.languages.len(), 1, "{refusal:?}");
        assert_eq!(refusal.languages[0].language, "rust");
        assert!(refusal.supported.is_empty(), "{refusal:?}");
        assert!(
            err.to_string()
                .contains("No code languages are declared in settings.db"),
            "{err}"
        );
        assert_untouched(&observer, &artifact).await;
        assert!(node_paths(&observer, &artifact).await.is_empty());
    }

    #[tokio::test]
    async fn a_per_call_ignore_makes_the_same_ingest_pass() {
        let repo = repo_with(&[("lib.rs", "fn f() {}\n"), ("solver.jl", "f(x) = x\n")]);
        let artifact = ArtifactRef::new("github.com/me/julia-ignored", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = embedding_pipeline(storage, blobs)
            .with_call_ignore(CallIgnore::new(&["*.jl"]).expect("pattern"))
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("the ignored file is out of the ingest");
        assert_eq!(report.files_ignored_by_call, 1);
        assert_eq!(report.ignore_patterns, ["*.jl"]);
        let paths = node_paths(&observer, &artifact).await;
        assert!(paths.contains("lib.rs"), "{paths:?}");
        assert!(!paths.contains("solver.jl"), "{paths:?}");
    }

    #[tokio::test]
    async fn a_pdf_without_a_reader_refuses_before_any_write() {
        let repo = repo_with(&[
            ("README.md", "# Doc\n\nBody.\n"),
            ("paper.pdf", "%PDF-1.4\n"),
        ]);
        let artifact = ArtifactRef::new("github.com/me/pdf-no-reader", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let err = embedding_pipeline(storage, blobs)
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect_err("no reader for the PDF");
        let IngestError::Unparseable(refusal) = &err else {
            panic!("expected Unparseable, got {err:?}");
        };
        assert_eq!(
            refusal.formats[0].reason,
            crate::unparseable::UnparseableReason::NeedsReader {
                setting: "doc.pdfium_lib_path".into()
            }
        );
        assert_untouched(&observer, &artifact).await;
    }

    struct CountingGate(AtomicUsize);

    impl PlanGate for CountingGate {
        fn check(&self, _plan: &crate::IngestPlan) -> Result<(), PlanRefusal> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    /// Every tracing event's fields, as `name=value;` lines.
    #[derive(Default)]
    struct Events(std::sync::Mutex<Vec<String>>);
    impl tracing::Subscriber for Events {
        fn enabled(&self, _: &tracing::Metadata<'_>) -> bool {
            true
        }
        fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
            tracing::span::Id::from_u64(1)
        }
        fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}
        fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}
        fn event(&self, event: &tracing::Event<'_>) {
            let mut fields = String::new();
            event.record(
                &mut |field: &tracing::field::Field, value: &dyn std::fmt::Debug| {
                    use std::fmt::Write;
                    write!(&mut fields, "{}={value:?};", field.name()).unwrap();
                },
            );
            self.0.lock().unwrap().push(fields);
        }
        fn enter(&self, _: &tracing::span::Id) {}
        fn exit(&self, _: &tracing::span::Id) {}
    }

    #[test]
    fn a_failed_split_phase_logs_an_incomplete_end() {
        let events = std::sync::Arc::new(Events::default());
        let timings = Timings::default();
        let artifact = ArtifactRef::new("github.com/me/incomplete-phase", "main").unwrap();
        tracing::subscriber::with_default(events.clone(), || {
            let mut phase = PhaseClock::start(&timings, &artifact, "lsp.passes");
            phase.started -= std::time::Duration::from_millis(300);
            phase.end_head("lsp.warmup", std::time::Duration::from_millis(200));
            drop(phase);
            PhaseClock::start(&timings, &artifact, "parse").finish(1);
        });
        let events = events.0.lock().unwrap();
        let calls: Vec<_> = events
            .iter()
            .filter(|line| line.contains("phase=\"lsp.passes\""))
            .collect();
        assert!(
            calls
                .iter()
                .any(|line| line.contains("ingest phase ended before completion")),
            "{events:?}"
        );
        assert!(
            !calls
                .iter()
                .any(|line| line.contains("ingest phase finished")),
            "{events:?}"
        );
        assert!(
            events
                .iter()
                .any(|line| line.contains("phase=\"parse\"")
                    && line.contains("ingest phase finished")),
            "{events:?}"
        );
        assert!(
            !events.iter().any(|line| line.contains("phase=\"parse\"")
                && line.contains("ingest phase ended before completion")),
            "{events:?}"
        );
        let summary = timings.summary();
        assert_eq!(summary.phases.len(), 3);
        assert_eq!(summary.lsp_warmup_ms, 200);
        assert!(summary.lsp_queries_ms >= 100, "{summary:?}");
    }

    /// The passes are timed after the warm-up, in the order they ended, each
    /// with its edge count when the fold gave one; `lsp.passes` ends last,
    /// finished only when the fold succeeded.
    #[test]
    fn the_passes_are_timed_after_the_warm_up_in_the_order_they_ended() {
        let ms = std::time::Duration::from_millis;
        // Re-exports ended first; no session asked declared bodies.
        let spans = [
            (3, ms(10)),
            (0, ms(40)),
            (1, ms(30)),
            (2, ms(20)),
            (4, ms(0)),
        ];
        let order = [
            "lsp.warmup",
            "lsp.re_exports",
            "lsp.calls",
            "lsp.imports",
            "lsp.implements",
            "lsp.declared_bodies",
            "lsp.passes",
        ];
        for (case, counts, passes_end) in [
            ("folded", Some([1, 2, 3, 4, 5]), "ingest phase finished"),
            ("failed", None, "ingest phase ended before completion"),
        ] {
            let events = std::sync::Arc::new(Events::default());
            let timings = Timings::default();
            let artifact = ArtifactRef::new("github.com/me/pass-timing", "main").unwrap();
            tracing::subscriber::with_default(events.clone(), || {
                let mut passes = PhaseClock::start(&timings, &artifact, "lsp.passes");
                passes.started -= ms(300);
                record_passes(passes, ms(200), &spans, counts);
            });
            let summary = timings.summary();
            let names: Vec<_> = summary.phases.iter().map(|(phase, _)| *phase).collect();
            assert_eq!(names, order, "{case}");
            assert_eq!(summary.lsp_warmup_ms, 200, "{case}");
            let events = events.0.lock().unwrap();
            let line = |phase: &str| {
                events
                    .iter()
                    .find(|line| line.contains(&format!("phase=\"{phase}\";")))
                    .cloned()
                    .unwrap_or_default()
            };
            for (at, phase) in lsp_passes::PASSES.iter().enumerate() {
                let items = counts.map(|counts| format!("items={};", counts[at]));
                assert_eq!(
                    items.is_some_and(|items| line(phase).contains(&items)),
                    counts.is_some(),
                    "{case} {phase}: {events:?}"
                );
            }
            assert!(
                events.iter().any(|line| line.contains("phase=\"lsp.passes\";")
                    && line.contains(passes_end)),
                "{case}: {events:?}"
            );
        }
    }

    #[test]
    fn finished_and_split_phases_are_recorded_once() {
        let timings = Timings::default();
        let artifact = ArtifactRef::new("github.com/me/finished-phase-timing", "main").unwrap();
        PhaseClock::start(&timings, &artifact, "parse").finish(1);
        let mut calls = PhaseClock::start(&timings, &artifact, "lsp.passes");
        calls.started -= std::time::Duration::from_millis(300);
        let started = calls.started;
        calls.end_head("lsp.warmup", std::time::Duration::from_millis(200));
        assert_eq!(
            calls.started,
            started + std::time::Duration::from_millis(200)
        );
        calls.finish(1);
        let summary = timings.summary();
        assert_eq!(summary.phases.len(), 3, "{summary:?}");
        assert_eq!(summary.lsp_warmup_ms, 200);
        assert!(summary.lsp_queries_ms >= 100, "{summary:?}");
        assert_eq!(summary.phases[2].0, "lsp.passes");
    }

    #[test]
    fn a_failed_phase_keeps_its_elapsed_time_in_the_totals() {
        let timings = Timings::default();
        let artifact = ArtifactRef::new("github.com/me/failed-phase-timing", "main").unwrap();
        let failed = || -> Result<(), ()> {
            let mut phase = PhaseClock::start(&timings, &artifact, "lsp.passes");
            phase.started -= std::time::Duration::from_millis(250);
            Err(())?;
            phase.finish(0);
            Ok(())
        };
        assert!(failed().is_err());
        let summary = timings.summary();
        assert_eq!(summary.phases.len(), 1);
        assert_eq!(summary.phases[0].0, "lsp.passes");
        assert!(summary.lsp_queries_ms >= 250, "{summary:?}");
    }

    /// A server's start and warm-up are reported apart from Hylla's own
    /// structural work and from the queries that follow them, so no total
    /// hides where the time went. The passes run side by side, so their own
    /// phases overlap: only `lsp.passes`, their wall time, is in a total.
    #[test]
    fn warm_up_is_timed_apart_from_structural_work_and_queries() {
        let timings = Timings::default();
        for (phase, ms) in [
            ("walk", 1),
            ("parse", 2),
            ("gate", 3),
            ("lsp.start", 10),
            ("assemble", 4),
            ("embedding.plan", 5),
            ("lsp.warmup", 20),
            ("lsp.calls", 100),
            ("lsp.imports", 200),
            ("lsp.passes", 250),
            ("embed", 1000),
            ("apply", 6),
        ] {
            timings.record(phase, ms);
        }
        let s = timings.summary();
        assert_eq!(
            (
                s.structural_ms,
                s.lsp_start_ms,
                s.lsp_warmup_ms,
                s.lsp_queries_ms,
                s.embedding_ms
            ),
            (21, 10, 20, 250, 1000)
        );
        assert_eq!(s.phases.len(), 12);
    }

    /// A parsed file is parsed ONCE per ingest: its nodes, its cross-file facts
    /// and the kinds the plan gate checks all come off that one tree. Markdown
    /// included: a tree built anywhere but the ingest's parser goes uncounted.
    #[tokio::test]
    async fn every_code_file_is_parsed_once_for_build_facts_and_gate() {
        let repo = fixture_repo();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let gate = Arc::new(CountingGate(AtomicUsize::new(0)));
        let pl = embedding_pipeline(storage, blobs).with_plan_gate(gate.clone());
        pl.ingest(
            &utf8_root(&repo),
            ArtifactRef::new("github.com/me/parse-once", "main").unwrap(),
            Snapshot::committed(1).unwrap(),
        )
        .await
        .expect("ingest");
        assert_eq!(gate.0.load(Ordering::Relaxed), 1, "the gate ran");
        assert_eq!(
            pl.parser.parses(),
            10,
            "eight Rust files, one JSON file and one Markdown file, each parsed once"
        );
    }

    /// Every open node and edge of `artifact`, keyed and serialized with its
    /// version window left out, so two ingests of the same bytes compare equal
    /// exactly when they leave the same graph open.
    async fn open_graph(
        storage: &SqliteStorage,
        artifact: &ArtifactRef,
    ) -> (BTreeMap<String, String>, BTreeSet<String>) {
        let scope = Scope::Artifact(artifact.clone());
        let unversioned = hylla_model::SnapshotWindow::open(Snapshot::new(0));
        let mut nodes = BTreeMap::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            let mut node = node.expect("node row");
            node.version = unversioned;
            let key = node.core.id.to_string();
            let row = serde_json::to_string(&node).expect("serialize node");
            assert!(nodes.insert(key, row).is_none(), "one open row per node");
        }
        let mut edges = BTreeSet::new();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(scope),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            let mut edge = edge.expect("edge row");
            edge.version = unversioned;
            edges.insert(serde_json::to_string(&edge).expect("serialize edge"));
        }
        (nodes, edges)
    }

    /// The checked-in foundation fixture (Rust, TypeScript, JavaScript,
    /// Python, Go) copied to a fresh directory, so an ingest never reads the
    /// repository it is part of.
    fn foundation_fixture() -> TempDir {
        fn copy(from: &std::path::Path, to: &std::path::Path) {
            std::fs::create_dir_all(to).expect("mkdir");
            for entry in std::fs::read_dir(from).expect("read fixture dir") {
                let entry = entry.expect("fixture entry");
                let target = to.join(entry.file_name());
                if entry.file_type().expect("file type").is_dir() {
                    copy(&entry.path(), &target);
                } else {
                    std::fs::copy(entry.path(), target).expect("copy fixture file");
                }
            }
        }
        let dir = TempDir::new().expect("tempdir");
        let fixture = std::path::Path::new(hylla_config::source_root::test_package_dir_str())
            .join("../../fixtures/foundation");
        copy(&fixture, dir.path());
        dir
    }

    /// A second ingest of an unchanged tree leaves the open graph exactly as
    /// the first left it: every node and every edge.
    #[tokio::test]
    async fn an_unchanged_reingest_leaves_the_open_graph_identical() {
        let repo = foundation_fixture();
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("github.com/me/unchanged-reingest", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        // The call leaves `go.mod` out, so the graph holds the code alone.
        let pl = embedding_pipeline(storage.clone(), blobs)
            .with_call_ignore(CallIgnore::new(&["go.mod"]).expect("pattern"));
        pl.ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("first ingest");
        let first = open_graph(&storage, &artifact).await;
        pl.ingest(&root, artifact.clone(), Snapshot::committed(2).unwrap())
            .await
            .expect("second ingest");
        let second = open_graph(&storage, &artifact).await;
        let dropped: Vec<&String> = first
            .0
            .keys()
            .filter(|id| !second.0.contains_key(*id))
            .collect();
        assert!(dropped.is_empty(), "the second ingest closed {dropped:?}");
        assert_eq!(first.0, second.0, "open nodes");
        assert_eq!(first.1, second.1, "open edges");
    }

    /// One ingest of the foundation fixture writes one row per piece and no
    /// slot row beside a declaration.
    #[tokio::test]
    async fn the_foundation_fixture_writes_no_slot_row() {
        let repo = foundation_fixture();
        let root = utf8_root(&repo);
        let artifact = ArtifactRef::new("github.com/me/row-count", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let pl = embedding_pipeline(storage.clone(), blobs)
            .with_call_ignore(CallIgnore::new(&["go.mod"]).expect("pattern"));
        let report = pl
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await
            .expect("ingest");
        let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
        for node in node_rows(&storage, &Scope::Artifact(artifact), None).await {
            *by_kind.entry(node.core.kind.to_string()).or_default() += 1;
        }
        let rows: usize = by_kind.values().sum();
        eprintln!(
            "foundation rows: {rows}, nodes_written: {}, by kind: {by_kind:?}",
            report.nodes_written
        );
        assert!(
            !by_kind.contains_key(hylla_model::SLOT_ANCHOR_KIND),
            "{by_kind:?}"
        );
        assert_eq!(rows, FOUNDATION_ROWS, "{by_kind:?}");
    }

    /// The open rows one ingest of the foundation fixture writes.
    const FOUNDATION_ROWS: usize = 128;

    /// A function renamed while another calls it: the next ingest closes the
    /// call edge to the old id and opens one to the new id. Each ingest gets
    /// a fresh scripted server that answers the call rust-analyzer finds at
    /// that commit.
    #[tokio::test(flavor = "multi_thread")]
    async fn a_renamed_callee_moves_its_call_edge_to_the_new_id() {
        let dir = TempDir::new().expect("tempdir");
        let root = utf8_root(&dir);
        let mut fixture = [
            (
                "rust/Cargo.toml",
                "[package]\nname = \"renamed_callee\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[workspace]\n",
            ),
            ("rust/src/lib.rs", "pub mod a;\npub mod b;\n"),
            (
                "rust/src/a.rs",
                "pub fn f() -> i32 {\n    crate::b::g()\n}\n",
            ),
            ("rust/src/b.rs", "pub fn g() -> i32 {\n    1\n}\n"),
        ];
        let artifact = ArtifactRef::new("github.com/me/renamed-callee", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (_ws, workspace) = workspace_base();
        let id = |path: &str| format!("github.com/me/renamed-callee@main/rust/src/{path}");
        async fn open_calls(
            storage: &SqliteStorage,
            artifact: &ArtifactRef,
        ) -> BTreeSet<(String, String)> {
            let mut calls = BTreeSet::new();
            let mut rows = storage.edges(hylla_model::EdgeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            });
            while let Some(edge) = rows.next().await {
                let edge = edge.expect("edge row");
                if edge.relation_kind.as_deref() == Some("calls") {
                    calls.insert((edge.from.to_string(), edge.to.to_string()));
                }
            }
            calls
        }
        for (at, callee) in [(1, "g"), (2, "h")] {
            fixture[2].1 = if callee == "g" {
                "pub fn f() -> i32 {\n    crate::b::g()\n}\n"
            } else {
                "pub fn f() -> i32 {\n    crate::b::h()\n}\n"
            };
            fixture[3].1 = if callee == "g" {
                "pub fn g() -> i32 {\n    1\n}\n"
            } else {
                "pub fn h() -> i32 {\n    1\n}\n"
            };
            commit_files(&root, &fixture);
            let (blobs, _bd) = blob_store();
            IngestPipeline::<_, PdfiumDocLoader, _>::new(storage.clone(), None, blobs)
                .with_embedding_units(crate::testing::shipped_embedding_units())
                .with_structural_only()
                .with_language_servers(
                    Script::Calls(if callee == "g" {
                        &[("f", "g")]
                    } else {
                        &[("f", "h")]
                    })
                    .rust()
                    .in_workspace_root(workspace.clone())
                    .with_session_bounds(session_bounds(std::time::Duration::from_secs(60)))
                    .with_session_pool_policy(warm(std::time::Duration::ZERO)),
                )
                .ingest(&root, artifact.clone(), Snapshot::committed(at).unwrap())
                .await
                .unwrap_or_else(|e| panic!("ingest {at}: {e}"));
            let calls = open_calls(&storage, &artifact).await;
            assert_eq!(
                calls,
                BTreeSet::from([(id("a.rs/f"), id(&format!("b.rs/{callee}")))]),
                "the open call edges after ingest {at}"
            );
        }
    }

    /// The shipped unit rules with one graph-only Rust kind declared a
    /// container instead: a declaration that changes what a node embeds.
    fn rust_rule_reclassified() -> crate::EmbeddingUnits {
        use hylla_model::{UnitClass, UnitRules};
        let rules: Vec<UnitRules> = hylla_settings::shipped_unit_rules()
            .expect("shipped seed parses")
            .into_iter()
            .map(|rule| {
                if rule.language() != "rust" {
                    return rule;
                }
                let flip = rule
                    .iter()
                    .find(|(_, class)| *class == UnitClass::GraphOnly)
                    .map(|(kind, _)| kind.to_owned())
                    .expect("a graph-only rust kind");
                let classes: Vec<(String, UnitClass)> = rule
                    .iter()
                    .map(|(kind, class)| {
                        let class = if kind == flip {
                            UnitClass::Container
                        } else {
                            class
                        };
                        (kind.to_owned(), class)
                    })
                    .collect();
                UnitRules::new("rust", classes)
                    .expect("one class per kind")
                    .with_call_hierarchy(rule.call_hierarchy_kinds().map(str::to_owned))
                    .with_re_exports(rule.re_exports().cloned())
                    .expect("the shipped re-export rule")
            })
            .collect();
        crate::EmbeddingUnits::new(rules).expect("one declaration per language")
    }

    /// A kept row keeps the vectors it was made with, so an ingest under
    /// another embedding model, or another per-language unit rule, keeps no
    /// row: every one is written and embedded again. Under the same
    /// declaration again, every row is kept.
    #[tokio::test]
    async fn a_changed_embedding_declaration_keeps_no_row() {
        async fn ingest(
            storage: &SqliteStorage,
            blob_dir: &TempDir,
            root: &Utf8Path,
            artifact: &ArtifactRef,
            at: i64,
            runtime: ContentEmbeddingRuntime,
            units: crate::EmbeddingUnits,
        ) -> IngestReport {
            let blobs = FsBlobStore::new(
                Utf8PathBuf::from_path_buf(blob_dir.path().to_path_buf()).expect("utf8"),
            );
            pipeline(storage.clone(), blobs)
                .with_content_embedding(runtime)
                .with_embedding_units(units)
                .ingest(root, artifact.clone(), Snapshot::committed(at).unwrap())
                .await
                .expect("ingest")
        }
        let embedded = |report: &IngestReport| -> u64 {
            serde_json::to_value(&report.embedding).expect("report serializes")["embedded"]
                .as_u64()
                .unwrap_or(0)
        };
        let artifact = ArtifactRef::new("github.com/me/redeclared", "main").unwrap();
        let storage = embedding_store().await;
        let (_, blob_dir) = blob_store();
        let repo = repo_with(&[("lib.rs", "pub fn foo() -> i32 {\n    1\n}\n")]);
        let root = utf8_root(&repo);
        let shipped = crate::testing::shipped_embedding_units;
        let model_a = crate::testing::content_embedding_runtime;
        let model_b = || crate::testing::content_embedding_runtime_for_model("another/model");

        let first = ingest(
            &storage,
            &blob_dir,
            &root,
            &artifact,
            1,
            model_a(),
            shipped(),
        )
        .await;
        let written = first.nodes_written;
        assert!(written > 0 && embedded(&first) > 0, "{first:?}");
        let same = ingest(
            &storage,
            &blob_dir,
            &root,
            &artifact,
            2,
            model_a(),
            shipped(),
        )
        .await;
        assert_eq!(
            (same.nodes_written, same.unchanged.nodes),
            (0, written),
            "same declaration, same bytes: every row kept"
        );

        let other_model = ingest(
            &storage,
            &blob_dir,
            &root,
            &artifact,
            3,
            model_b(),
            shipped(),
        )
        .await;
        assert_eq!(
            (other_model.nodes_written, other_model.unchanged.nodes),
            (written, 0),
            "another model: every row written again"
        );
        assert!(
            embedded(&other_model) > 0,
            "and embedded again: {other_model:?}"
        );
        let again = ingest(
            &storage,
            &blob_dir,
            &root,
            &artifact,
            4,
            model_b(),
            shipped(),
        )
        .await;
        assert_eq!((again.nodes_written, again.unchanged.nodes), (0, written));

        let other_rule = ingest(
            &storage,
            &blob_dir,
            &root,
            &artifact,
            5,
            model_b(),
            rust_rule_reclassified(),
        )
        .await;
        assert_eq!(
            (other_rule.nodes_written, other_rule.unchanged.nodes),
            (written, 0),
            "another rule for the language: every row written again"
        );
    }

    /// A declaration renamed on the third ingest, after an unchanged second
    /// one, gets the id of its new path, and no alias edge joins the two.
    #[tokio::test]
    async fn a_rename_after_an_unchanged_reingest_opens_its_new_path() {
        let artifact = ArtifactRef::new("github.com/me/rename-after-reingest", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let pl = embedding_pipeline(storage.clone(), blobs);
        let repo = repo_with(&[("lib.rs", "pub fn foo() -> i32 {\n    1\n}\n")]);
        let root = utf8_root(&repo);
        for version in [1, 2] {
            pl.ingest(
                &root,
                artifact.clone(),
                Snapshot::committed(version).unwrap(),
            )
            .await
            .expect("ingest foo");
        }
        let function = |graph: &BTreeMap<String, String>| -> Vec<String> {
            graph
                .iter()
                .filter(|(_, row)| row.contains("code.function_item"))
                .map(|(id, _)| id.clone())
                .collect()
        };
        let before = function(&open_graph(&storage, &artifact).await.0);
        std::fs::write(
            repo.path().join("lib.rs"),
            "pub fn bar() -> i32 {\n    1\n}\n",
        )
        .expect("rename");
        pl.ingest(&root, artifact.clone(), Snapshot::committed(3).unwrap())
            .await
            .expect("ingest bar");
        let (nodes, edges) = open_graph(&storage, &artifact).await;
        assert_eq!(
            before,
            ["github.com/me/rename-after-reingest@main/lib.rs/foo"],
            "before the rename"
        );
        assert_eq!(
            function(&nodes),
            ["github.com/me/rename-after-reingest@main/lib.rs/bar"],
            "the renamed function is the node at its new path"
        );
        assert!(
            edges.iter().all(|e| !e.contains("renamed-to")),
            "{edges:#?}"
        );
    }

    /// Ingests `lib.rs` once per step, in order, and returns the open function
    /// slugs and any `renamed-to` edge as `(from slug, to slug)`: an ingest
    /// writes none.
    async fn rename_history(
        name: &str,
        steps: &[&str],
    ) -> (BTreeSet<String>, BTreeSet<(String, String)>) {
        let artifact = ArtifactRef::new(format!("github.com/me/{name}"), "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let pl = embedding_pipeline(storage.clone(), blobs);
        let repo = repo_with(&[("lib.rs", steps[0])]);
        let root = utf8_root(&repo);
        for (n, text) in steps.iter().enumerate() {
            std::fs::write(repo.path().join("lib.rs"), text).expect("write lib.rs");
            pl.ingest(
                &root,
                artifact.clone(),
                Snapshot::committed(n as i64 + 1).unwrap(),
            )
            .await
            .unwrap_or_else(|e| panic!("ingest {}: {e}", n + 1));
        }
        let slug = |id: &NodeId| -> String {
            let id = id.as_str();
            id.rsplit_once("lib.rs/")
                .map_or(id, |(_, slug)| slug)
                .to_string()
        };
        let scope = Scope::Artifact(artifact);
        let functions: BTreeSet<String> = storage
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                ..Default::default()
            })
            .filter_map(|node| async move {
                let node = node.expect("node row");
                (node.core.kind == "code.function_item").then_some(node.core.id)
            })
            .map(|id| slug(&id))
            .collect()
            .await;
        let renames: BTreeSet<(String, String)> = storage
            .edges(hylla_model::EdgeQuery {
                scope: Some(scope),
                ..Default::default()
            })
            .filter_map(|edge| async move {
                let edge = edge.expect("edge row");
                (edge.relation_kind.as_deref() == Some("renamed-to")).then_some(edge)
            })
            .map(|edge| (slug(&edge.from), slug(&edge.to)))
            .collect()
            .await;
        (functions, renames)
    }

    const ALPHA: &str = "pub fn alpha() -> i32 {\n    1\n}\n";
    const BETA: &str = "pub fn beta() -> i32 {\n    2\n}\n";
    const BETA2: &str = "pub fn beta2() -> i32 {\n    2\n}\n";
    const ZED: &str = "pub fn zed() -> i32 {\n    3\n}\n";

    fn slugs(names: &[&str]) -> BTreeSet<String> {
        names.iter().map(|s| (*s).to_string()).collect()
    }

    /// A function added two ingests after a delete is new: the open functions
    /// are the current names.
    #[tokio::test]
    async fn a_function_added_after_a_delete_is_not_the_deleted_one() {
        let (functions, renames) = rename_history(
            "added-after-delete",
            &[&format!("{ALPHA}\n{BETA}"), BETA, &format!("{BETA}\n{ZED}")],
        )
        .await;
        assert_eq!(functions, slugs(&["beta", "zed"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// A renamed sibling opens its new path; the unchanged sibling ahead of
    /// it keeps its own.
    #[tokio::test]
    async fn a_rename_of_a_later_sibling_opens_its_new_path() {
        let (functions, renames) = rename_history(
            "rename-later-sibling",
            &[&format!("{ALPHA}\n{BETA}"), &format!("{ALPHA}\n{BETA2}")],
        )
        .await;
        assert_eq!(functions, slugs(&["alpha", "beta2"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// A rename on the ingest after a sibling's deletion opens its new path.
    #[tokio::test]
    async fn a_rename_after_a_sibling_is_deleted_opens_its_new_path() {
        let (functions, renames) = rename_history(
            "rename-after-delete",
            &[&format!("{ALPHA}\n{BETA}"), BETA, BETA2],
        )
        .await;
        assert_eq!(functions, slugs(&["beta2"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// A rename in the same ingest as a sibling's deletion opens the renamed
    /// declaration's new path, never the deleted sibling's.
    #[tokio::test]
    async fn a_rename_beside_a_deletion_opens_its_new_path() {
        let (functions, renames) = rename_history(
            "rename-beside-delete",
            &[&format!("{ALPHA}\n{BETA}"), BETA2],
        )
        .await;
        assert_eq!(functions, slugs(&["beta2"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// A function added after a rename and an unchanged re-ingest is new: the
    /// open functions are the current names.
    #[tokio::test]
    async fn a_function_added_after_a_rename_is_not_the_renamed_one() {
        let renamed_pair = format!("{ALPHA}\n{BETA2}");
        let (functions, renames) = rename_history(
            "added-after-rename",
            &[
                &format!("{ALPHA}\n{BETA}"),
                &renamed_pair,
                &renamed_pair,
                &format!("{renamed_pair}\n{ZED}"),
            ],
        )
        .await;
        assert_eq!(functions, slugs(&["alpha", "beta2", "zed"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    const ALPHA2: &str = "pub fn alpha2() -> i32 {\n    1\n}\n";
    const ALPHA3: &str = "pub fn alpha3() -> i32 {\n    1\n}\n";
    const ALPHA4: &str = "pub fn alpha4() -> i32 {\n    1\n}\n";
    const ALPHA9: &str = "pub fn alpha9() -> i32 {\n    7\n}\n";

    /// Three renames in a row leave only the last name open.
    #[tokio::test]
    async fn three_renames_in_a_row_leave_only_the_last_name_open() {
        let (functions, renames) =
            rename_history("three-renames", &[ALPHA, ALPHA2, ALPHA3, ALPHA4]).await;
        assert_eq!(functions, slugs(&["alpha4"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// An unchanged ingest between two renames changes nothing: the last name
    /// is the open one.
    #[tokio::test]
    async fn a_second_rename_after_an_unchanged_reingest_opens_the_last_name() {
        let (functions, renames) =
            rename_history("rename-pause-rename", &[ALPHA, ALPHA2, ALPHA2, ALPHA3]).await;
        assert_eq!(functions, slugs(&["alpha3"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// Renamed back to its original name, a declaration is again the node at
    /// its original path.
    #[tokio::test]
    async fn a_rename_back_to_the_original_name_reopens_the_original_path() {
        let (functions, renames) = rename_history("rename-back", &[ALPHA, ALPHA2, ALPHA]).await;
        assert_eq!(functions, slugs(&["alpha"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// Renamed back and then renamed again, a declaration is the node at its
    /// last name's path.
    #[tokio::test]
    async fn a_rename_after_a_rename_back_opens_the_last_name() {
        let (functions, renames) =
            rename_history("rename-back-again", &[ALPHA, ALPHA2, ALPHA, ALPHA3]).await;
        assert_eq!(functions, slugs(&["alpha3"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// A renamed declaration that is then deleted is gone: a function added
    /// afterwards is new, neither the deleted one nor renamed.
    #[tokio::test]
    async fn a_function_added_after_a_renamed_one_is_deleted_is_new() {
        let (functions, renames) = rename_history(
            "rename-delete-add",
            &[
                &format!("{ALPHA}\n{BETA}"),
                &format!("{ALPHA2}\n{BETA}"),
                BETA,
                &format!("{BETA}\n{ZED}"),
            ],
        )
        .await;
        assert_eq!(functions, slugs(&["beta", "zed"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// A deleted renamed declaration hands nothing on: the sibling left in its
    /// place, renamed later, opens its own new path.
    #[tokio::test]
    async fn a_deleted_rename_hands_its_id_to_no_sibling() {
        let (functions, renames) = rename_history(
            "deleted-rename",
            &[
                &format!("{ALPHA}\n{BETA}"),
                &format!("{ALPHA2}\n{BETA}"),
                BETA,
                BETA2,
            ],
        )
        .await;
        assert_eq!(functions, slugs(&["beta2"]));
        assert!(renames.is_empty(), "{renames:?}");
    }

    /// Two functions of one name are `alpha` and `alpha-2` by their place;
    /// once the first is renamed, the second is `alpha` again: a clash
    /// suffix follows the current names alone.
    #[tokio::test]
    async fn a_clash_suffix_follows_the_current_names() {
        const NEW_ALPHA: &str = "pub fn alpha() -> i32 {\n    7\n}\n";
        let (functions, renames) = rename_history(
            "clash-suffix",
            &[
                &format!("{ALPHA}\n{NEW_ALPHA}"),
                &format!("{ALPHA9}\n{NEW_ALPHA}"),
            ],
        )
        .await;
        assert_eq!(functions, slugs(&["alpha", "alpha9"]));
        assert!(renames.is_empty(), "{renames:?}");
        let (functions, _) =
            rename_history("clash-suffix-before", &[&format!("{ALPHA}\n{NEW_ALPHA}")]).await;
        assert_eq!(functions, slugs(&["alpha", "alpha-2"]));
    }

    /// Ingests each step's files into one repository, one committed snapshot
    /// per step, on the real store.
    async fn ingest_steps(name: &str, steps: &[&[(&str, &str)]]) -> (SqliteStorage, ArtifactRef) {
        let artifact = ArtifactRef::new(format!("github.com/me/{name}"), "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let pl = embedding_pipeline(storage.clone(), blobs);
        let repo = repo_with(steps[0]);
        let root = utf8_root(&repo);
        for (n, files) in steps.iter().enumerate() {
            for (path, text) in *files {
                std::fs::write(repo.path().join(path), text).expect("write step file");
            }
            pl.ingest(
                &root,
                artifact.clone(),
                Snapshot::committed(n as i64 + 1).unwrap(),
            )
            .await
            .unwrap_or_else(|e| panic!("{name}: ingest {}: {e}", n + 1));
        }
        (storage, artifact)
    }

    /// The ids of every `kind` node under `file`, cut to what follows the
    /// file's own segment: open now when `at` is `None`, else at that
    /// committed snapshot.
    async fn paths_under(
        storage: &SqliteStorage,
        artifact: &ArtifactRef,
        file: &str,
        kind: &str,
        at: Option<i64>,
    ) -> BTreeSet<String> {
        let prefix = format!("{}/", crate::builder::code::file_node_id(artifact, file));
        storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                kinds: vec![kind.into()],
                snapshot: at.map(|v| SnapshotPredicate::at(Snapshot::committed(v).unwrap())),
                ..Default::default()
            })
            .filter_map(|node| {
                let prefix = prefix.clone();
                async move {
                    let id = node.expect("node row").core.id.to_string();
                    id.strip_prefix(&prefix).map(str::to_owned)
                }
            })
            .collect()
            .await
    }

    /// Every open `contains` edge under `file`, each end cut as
    /// [`paths_under`] cuts it.
    async fn open_contains_under(
        storage: &SqliteStorage,
        artifact: &ArtifactRef,
        file: &str,
    ) -> BTreeSet<(String, String)> {
        let prefix = format!("{}/", crate::builder::code::file_node_id(artifact, file));
        let cut = |id: &NodeId| id.as_str().strip_prefix(&prefix).map(str::to_owned);
        storage
            .edges(hylla_model::EdgeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|edge| edge.expect("edge row"))
            .filter(|edge| edge.edge_family == hylla_model::EdgeFamily::Contains)
            .filter_map(|edge| Some((cut(&edge.from)?, cut(&edge.to)?)))
            .collect()
    }

    fn path_set(paths: &[&str]) -> BTreeSet<String> {
        paths.iter().map(|p| (*p).to_owned()).collect()
    }

    const SECTION: &str = crate::builder::MARKDOWN_SECTION_KIND;
    const FUNCTION: &str = "code.function_item";
    const GUIDE_SETUP_FIRST: &str =
        "# Guide\n\n## Setup\n\nInstall it.\n\n# Guide\n\n## Usage\n\nRun it.\n";
    const GUIDE_USAGE_FIRST: &str =
        "# Guide\n\n## Usage\n\nRun it.\n\n# Guide\n\n## Setup\n\nInstall it.\n";
    const README_ALPHA: &str = "# Alpha\n\nText.\n";
    const README_BETA: &str = "# Beta\n\nText.\n";

    /// Two headings of one name swap places: each id is its path, so the
    /// child under `guide` is the one that sits there now, and the edge to
    /// the child that left closes rather than following the old id.
    #[tokio::test]
    async fn same_named_headings_that_change_order_keep_no_id_on_a_moved_heading() {
        let (storage, artifact) = ingest_steps(
            "heading-order",
            &[
                &[("README.md", GUIDE_SETUP_FIRST)],
                &[("README.md", GUIDE_USAGE_FIRST)],
            ],
        )
        .await;
        assert_eq!(
            paths_under(&storage, &artifact, "README.md", SECTION, Some(1)).await,
            path_set(&["guide", "guide/setup", "guide-2", "guide-2/usage"]),
            "before"
        );
        assert_eq!(
            paths_under(&storage, &artifact, "README.md", SECTION, None).await,
            path_set(&["guide", "guide/usage", "guide-2", "guide-2/setup"]),
            "after"
        );
        let contains = open_contains_under(&storage, &artifact, "README.md").await;
        for (from, to, open) in [
            ("guide", "guide/usage", true),
            ("guide-2", "guide-2/setup", true),
            ("guide", "guide/setup", false),
            ("guide-2", "guide-2/usage", false),
        ] {
            assert_eq!(
                contains.contains(&(from.to_owned(), to.to_owned())),
                open,
                "{from} -> {to}: {contains:?}"
            );
        }
    }

    /// `Foo`, `Foo`, `Foo 2` mint three ids, in either order: a literal
    /// `foo-2` never shares an id with a stepped one.
    #[tokio::test]
    async fn foo_foo_foo_2_never_makes_two_foo_2_ids() {
        let (storage, artifact) = ingest_steps(
            "foo-foo-foo-2",
            &[&[
                ("a.md", "# Foo\n\none\n\n# Foo\n\ntwo\n\n# Foo 2\n\nthree\n"),
                ("b.md", "# Foo 2\n\nthree\n\n# Foo\n\none\n\n# Foo\n\ntwo\n"),
            ]],
        )
        .await;
        for (file, expected) in [
            ("a.md", ["foo", "foo-2", "foo-2-2"]),
            ("b.md", ["foo-2", "foo", "foo-3"]),
        ] {
            assert_eq!(
                paths_under(&storage, &artifact, file, SECTION, None).await,
                path_set(&expected),
                "{file}"
            );
        }
    }

    /// The code and Markdown fixture every rename test below ingests: one
    /// function and one heading, both renamed by the second step.
    async fn renamed_fixture(name: &str) -> (SqliteStorage, ArtifactRef) {
        ingest_steps(
            name,
            &[
                &[("lib.rs", ALPHA), ("README.md", README_ALPHA)],
                &[("lib.rs", BETA), ("README.md", README_BETA)],
            ],
        )
        .await
    }

    /// A plain rename closes the old node and opens a new one at the new
    /// path, for code and Markdown alike; a head read holds only the new one,
    /// and no alias edge joins them.
    #[tokio::test]
    async fn a_plain_rename_closes_the_old_node_and_opens_the_new_one() {
        let (storage, artifact) = renamed_fixture("plain-rename").await;
        for (file, kind, old, new) in [
            ("lib.rs", FUNCTION, "alpha", "beta"),
            ("README.md", SECTION, "alpha", "beta"),
        ] {
            assert_eq!(
                paths_under(&storage, &artifact, file, kind, Some(1)).await,
                path_set(&[old]),
                "{file} before"
            );
            assert_eq!(
                paths_under(&storage, &artifact, file, kind, None).await,
                path_set(&[new]),
                "{file} at head"
            );
        }
        let aliases: Vec<Edge> = storage
            .edges(hylla_model::EdgeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|edge| edge.expect("edge row"))
            .filter(|edge| edge.relation_kind.as_deref() == Some("renamed-to"))
            .collect();
        assert!(aliases.is_empty(), "{aliases:?}");
    }

    /// No slot row is written for code or Markdown, at either snapshot.
    #[tokio::test]
    async fn no_slot_row_exists_after_ingest() {
        let (storage, artifact) = renamed_fixture("no-slot-rows").await;
        for at in [Some(1), Some(2), None] {
            let rows: Vec<String> = storage
                .nodes(NodeQuery {
                    scope: Some(Scope::Artifact(artifact.clone())),
                    kinds: vec![hylla_model::node::SLOT_ANCHOR_KIND.into()],
                    snapshot: at.map(|v| SnapshotPredicate::at(Snapshot::committed(v).unwrap())),
                    ..Default::default()
                })
                .map(|node| node.expect("node row").core.id.to_string())
                .collect()
                .await;
            assert!(rows.is_empty(), "at {at:?}: {rows:?}");
        }
    }

    /// An exact read by id finds each node by its path: the new path at the
    /// new snapshot, the old path only at the old one.
    #[tokio::test]
    async fn an_exact_read_finds_a_renamed_node_by_its_path() {
        let (storage, artifact) = renamed_fixture("exact-read-rename").await;
        let scope = Scope::Artifact(artifact.clone());
        let at = |v: i64| Snapshot::committed(v).unwrap();
        for file in ["lib.rs", "README.md"] {
            let id = |name: &str| {
                crate::builder::build_id(&artifact, &[file.to_owned(), name.to_owned()])
            };
            for (name, snapshot, found) in [
                ("alpha", 1, true),
                ("beta", 1, false),
                ("alpha", 2, false),
                ("beta", 2, true),
            ] {
                let read = storage.get_node_at(&scope, &id(name), at(snapshot)).await;
                assert_eq!(
                    read.as_ref().map(|node| node.core.id.clone()).ok(),
                    found.then(|| id(name)),
                    "{file} {name} at {snapshot}: {read:?}"
                );
            }
        }
    }

    /// After a rename the file still rebuilds byte for byte from the content
    /// rows open at head.
    #[tokio::test]
    async fn a_renamed_file_rebuilds_byte_for_byte_from_the_graph() {
        let first = format!("{ALPHA}\n{BETA}");
        let renamed = format!("{ALPHA2}\n{BETA}");
        let (storage, artifact) = ingest_steps(
            "rename-rebuild",
            &[
                &[("lib.rs", first.as_str())],
                &[("lib.rs", renamed.as_str())],
            ],
        )
        .await;
        let mut carriers: Vec<(u64, u64, String)> = storage
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact)),
                ..Default::default()
            })
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .map(|node| node.expect("node row"))
            .filter_map(|node| {
                let locator = node.core.locator.as_ref()?;
                (locator.file_path == "lib.rs").then_some(())?;
                Some((locator.start_byte, locator.end_byte, node.core.content?))
            })
            .collect();
        carriers.sort();
        let mut cursor = 0;
        let mut rebuilt = String::new();
        for (start, end, content) in carriers {
            assert!(start >= cursor, "bytes {start}..{end} held twice");
            rebuilt.push_str(&content);
            cursor = end;
        }
        assert_eq!(rebuilt, renamed);
    }

    /// Parses run on the blocking pool, never more at once than the declared
    /// concurrency. Hold the first wave inside the parser to prove real overlap;
    /// keep measuring the peak across every file.
    #[tokio::test]
    async fn parses_in_flight_never_exceed_the_declared_concurrency() {
        const BOUND: usize = 2;
        let repo = fixture_repo();
        let cancel = CancelToken::new();
        let (blobs, _bd) = blob_store();
        let mut pl = embedding_pipeline(embedding_store().await, blobs);
        pl.parser = Arc::new(FileParser::gated(BOUND));
        let report = pl
            .ingest_inner(
                &utf8_root(&repo),
                ArtifactRef::new("github.com/me/parse-bound", "main").unwrap(),
                Snapshot::committed(1).unwrap(),
                IngestRunOptions {
                    cancel: &cancel,
                    concurrency: BOUND,
                    publication_mapping: None,
                    operation_identity: None,
                    request_trace: None,
                },
            )
            .await
            .expect("ingest");
        assert!(
            report.files_ingested > 2 * BOUND as u64,
            "more files than the bound"
        );
        assert_eq!(
            pl.parser.peak_parses_in_flight(),
            BOUND,
            "parses overlap up to the bound and never past it"
        );
    }

    /// No declaration can make an unparseable file parse, so that refusal comes
    /// before the prompt gate and wins over a failed server probe: the gate never
    /// runs, and an absent declared server is never reported.
    #[tokio::test]
    async fn the_unparseable_refusal_precedes_the_prompt_gate_and_server_probe() {
        let repo = repo_with(&[("lib.rs", "fn f() {}\n"), ("book.epub", "")]);
        let artifact = ArtifactRef::new("github.com/me/order", "main").unwrap();
        let storage = embedding_store().await;
        let (blobs, _bd) = blob_store();
        let gate = Arc::new(CountingGate(AtomicUsize::new(0)));
        let absent = LanguageServers::new([(
            "rust".to_owned(),
            vec![crate::lsp::detect::ServerCandidate::new(
                "hylla-absent-rust-analyzer",
                Vec::new(),
            )],
        )])
        .with_language_requirements(shipped_requirements());
        let pl = embedding_pipeline(storage, blobs)
            .with_language_servers(absent.with_failed_probes())
            .with_plan_gate(gate.clone());
        let err = pl
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect_err("refused");
        assert!(matches!(err, IngestError::Unparseable(_)), "{err:?}");
        assert_eq!(gate.0.load(Ordering::Relaxed), 0, "the gate ran first");

        let err = pl
            .with_call_ignore(CallIgnore::new(&["*.epub"]).expect("pattern"))
            .ingest(&utf8_root(&repo), artifact, Snapshot::committed(1).unwrap())
            .await
            .expect_err("the absent server refuses once the file is ignored");
        assert!(
            matches!(err, IngestError::LanguageServerMissing(_)),
            "{err:?}"
        );
        if let IngestError::LanguageServerMissing(missing) = err {
            assert_eq!(missing.language, "rust");
            assert_eq!(missing.expected.len(), 1);
            assert_eq!(missing.expected[0].command, "hylla-absent-rust-analyzer");
            assert_eq!(missing.expected[0].cause, "executable not found");
        }
        assert_eq!(gate.0.load(Ordering::Relaxed), 1);
    }

    #[tokio::test]
    async fn a_dockerfile_honours_the_call_ignore() {
        let repo = repo_with(&[("lib.rs", "fn f() {}\n"), ("Dockerfile", "FROM scratch\n")]);
        let run = |ignore: &[&str], id: &str| {
            let ignore = CallIgnore::new(ignore).expect("pattern");
            let artifact = ArtifactRef::new(id, "main").unwrap();
            let root = utf8_root(&repo);
            async move {
                let storage = embedding_store().await;
                let observer = storage.clone();
                let (blobs, _bd) = blob_store();
                embedding_pipeline(storage, blobs)
                    .with_call_ignore(ignore)
                    .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
                    .await
                    .expect("ingest");
                node_paths(&observer, &artifact).await
            }
        };
        assert!(
            run(&[], "github.com/me/docker-kept")
                .await
                .contains("Dockerfile")
        );
        assert!(
            !run(&["Dockerfile"], "github.com/me/docker-ignored")
                .await
                .contains("Dockerfile")
        );
    }

    #[tokio::test]
    async fn a_type_that_does_not_cover_a_walked_kind_refuses_naming_files() {
        let repo = repo_with(&[
            ("README.md", "# Doc\n\nBody.\n"),
            ("Dockerfile", "FROM x\n"),
        ]);
        let artifact = ArtifactRef::new("github.com/me/not-a-paper", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let err = embedding_pipeline(storage, blobs)
            .with_artifact_type(ArtifactTypeCover {
                name: "paper".into(),
                covers: BTreeSet::from(["pdf".to_owned()]),
                split: type_split(hylla_model::Splitter::Lines, 4000),
            })
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect_err("a paper type does not cover markdown");
        let IngestError::TypeDoesNotCover(refusal) = &err else {
            panic!("expected TypeDoesNotCover, got {err:?}");
        };
        let kinds: Vec<&str> = refusal.uncovered.iter().map(|k| k.kind.as_str()).collect();
        assert_eq!(kinds, ["dockerfile", "markdown"]);
        assert_eq!(refusal.uncovered[1].files, [Utf8PathBuf::from("README.md")]);
        assert_untouched(&observer, &artifact).await;
    }

    /// One file of every light grammar bage parses ingests under the shipped
    /// `code` type with no opt-in, and each file holds blocks of its own
    /// beside its one file node. A `Containerfile` takes the Dockerfile route,
    /// and a `.cfg` that opens no section is the text fallback's lines under
    /// the INI declaration.
    #[tokio::test]
    async fn every_light_grammar_ingests_with_no_opt_in_into_blocks() {
        let files: [(&str, &str); 17] = [
            ("app.rb", "class Greeter\n  def hi\n    1\n  end\nend\n"),
            ("Dockerfile", "FROM alpine AS build\nRUN true\n"),
            ("svc/Containerfile", "FROM alpine\nCMD [\"true\"]\n"),
            ("schema.sql", "CREATE TABLE t (id INTEGER);\n"),
            ("setup.cfg", "[metadata]\nname = light\n"),
            ("haproxy.cfg", "global\n    maxconn 1\n"),
            ("requirements.txt", "hylla-light-one>=1.0\n"),
            ("env.zsh", "greet() {\n  print hi\n}\n"),
            ("tool.ps1", "function Get-Hi {\n    'hi'\n}\n"),
            ("go.mod", "module example.com/light\n\ngo 1.22\n"),
            (
                "api.proto",
                "syntax = \"proto3\";\nmessage Hi {\n  string name = 1;\n}\n",
            ),
            ("guide.rst", "Title\n=====\n\nBody.\n"),
            ("justfile", "build:\n    echo hi\n"),
            (
                "App.svelte",
                "<script>\n  function hi() {\n    return 1;\n  }\n</script>\n",
            ),
            ("App.vue", "<template>\n  <p>hi</p>\n</template>\n"),
            ("page.astro", "---\nconst hi = 1;\n---\n<p>{hi}</p>\n"),
            ("lib.rs", "pub fn f() -> i32 {\n    1\n}\n"),
        ];
        let repo = repo_with(&files);
        let (types, _) = hylla_settings::shipped_artifact_types().expect("shipped types");
        let code = types
            .into_iter()
            .find(|t| t.name.as_str() == "code")
            .expect("code ships");
        let artifact = ArtifactRef::new("github.com/me/light-grammars", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        embedding_pipeline(storage, blobs)
            .with_artifact_type(ArtifactTypeCover {
                name: "code".into(),
                covers: code.covers.iter().cloned().collect(),
                split: code.split,
            })
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("every light grammar ingests with no opt-in");
        let nodes: Vec<Node> = observer
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .map(|node| node.expect("node"))
            .collect()
            .await;
        for (path, _) in files {
            let kinds: Vec<&str> = nodes
                .iter()
                .filter(|n| n.core.locator.as_ref().is_some_and(|l| l.file_path == path))
                .map(|n| n.core.kind.as_str())
                .collect();
            assert_eq!(
                kinds
                    .iter()
                    .filter(|k| **k == hylla_model::node::SOURCE_FILE_KIND)
                    .count(),
                1,
                "{path}: {kinds:?}"
            );
            assert!(
                kinds
                    .iter()
                    .any(|k| k.starts_with("code.") && *k != "code.interstitial"),
                "{path} holds no block: {kinds:?}"
            );
        }
    }

    /// The plain-text route is the call's own default: a type that does not
    /// name `plain-text` still takes the files it reaches, while every other
    /// kind the type does not cover still refuses.
    #[tokio::test]
    async fn the_plain_text_route_is_honoured_under_any_type() {
        let paper = || ArtifactTypeCover {
            name: "paper".into(),
            covers: BTreeSet::from(["pdf".to_owned()]),
            split: type_split(hylla_model::Splitter::Lines, 40),
        };
        let run = |files: &'static [(&'static str, &'static str)], id: &'static str| async move {
            let repo = repo_with(files);
            let artifact = ArtifactRef::new(id, "main").unwrap();
            let storage = vector_store(crate::testing::dimension()).await;
            let observer = storage.clone();
            let (blobs, _bd) = blob_store();
            let result = pipeline(storage, blobs)
                .with_content_embedding(crate::testing::split_content_embedding_runtime(40))
                .with_embedding_units(crate::testing::shipped_embedding_units())
                .with_artifact_type(paper())
                .ingest(
                    &utf8_root(&repo),
                    artifact.clone(),
                    Snapshot::committed(1).unwrap(),
                )
                .await;
            (result, artifact_nodes(&observer, &artifact).await)
        };

        let (result, nodes) = run(&[("notes.txt", NOTES)], "github.com/me/paper-notes").await;
        result.expect("the default declares notes.txt");
        assert!(
            nodes
                .iter()
                .any(|n| n.core.kind.as_str() == "plain-text.File"),
            "notes.txt was split as plain text"
        );

        let (result, nodes) = run(
            &[("notes.txt", NOTES), ("rows.jsonl", "{\"a\":1}\n")],
            "github.com/me/paper-rows",
        )
        .await;
        let err = result.expect_err("paper does not cover jsonl");
        let IngestError::TypeDoesNotCover(refusal) = &err else {
            panic!("expected TypeDoesNotCover, got {err:?}");
        };
        let kinds: Vec<&str> = refusal.uncovered.iter().map(|k| k.kind.as_str()).collect();
        assert_eq!(kinds, ["jsonl"], "plain-text is never an uncovered kind");
        assert!(nodes.is_empty(), "the refusal wrote nothing");
    }

    /// The text Hylla's own pdfium loader reads off each page of `bytes`: what
    /// the chunks of that page must partition.
    async fn real_page_texts(loader: &hylla_doc::PdfiumDocLoader, bytes: &[u8]) -> Vec<String> {
        let (blobs, _bd) = blob_store();
        hylla_doc::DocLoader::load(loader, bytes.to_vec(), &blobs)
            .await
            .expect("the real loader reads the paper")
            .pages
            .into_iter()
            .map(|page| page.text)
            .collect()
    }

    /// A paper ingested with a declared split size: every page's text lands in
    /// `doc.Chunk` leaves no larger than the size, the leaves read back in
    /// order as the page byte for byte, and no byte is stored twice — neither
    /// between neighbouring chunks nor on the page itself.
    #[tokio::test]
    async fn a_paper_chunks_at_the_declared_size_with_every_byte_stored_once() {
        const SIZE: usize = 120;
        let Some(loader) = crate::testing::pdfium_loader_or_skip(
            "a_paper_chunks_at_the_declared_size_with_every_byte_stored_once",
        ) else {
            return;
        };
        let sentence = "Every eligible byte lands in exactly one chunk of the page.";
        let first: Vec<&str> = std::iter::repeat_n(sentence, 13).collect();
        let bytes = hylla_test_support::pdf::paged_pdf_bytes(&[
            first.as_slice(),
            &["A short second page."],
            &[],
        ]);
        let page_texts = real_page_texts(loader, &bytes).await;
        assert_eq!(page_texts.len(), 3, "the real loader read every page");
        assert!(
            page_texts[0].contains(sentence) && page_texts[2].trim().is_empty(),
            "control: the first page carries the text and the third none: {page_texts:?}"
        );
        let repo = TempDir::new().expect("tempdir");
        std::fs::write(repo.path().join("paper.pdf"), &bytes).expect("write paper");
        let artifact = ArtifactRef::new("github.com/me/declared-chunks", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        IngestPipeline::new(storage.clone(), Some(loader), blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(SIZE))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("ingest the paper");

        let mut nodes = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact)),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            nodes.push(node.expect("node row"));
        }
        for (index, text) in page_texts.iter().enumerate() {
            let page = nodes
                .iter()
                .find(|n| {
                    n.core.kind.as_str() == "doc.Page" && n.core.name == format!("page-{index}")
                })
                .unwrap_or_else(|| panic!("page {index} was minted"));
            assert_eq!(page.core.content, None, "page {index} holds no second copy");
            let prefix = format!("{}/chunk-", page.core.id.as_str());
            let mut chunks: Vec<(usize, &str)> = nodes
                .iter()
                .filter(|n| n.core.kind.as_str() == "doc.Chunk")
                .filter_map(|n| {
                    let ordinal = n.core.id.as_str().strip_prefix(&prefix)?.parse().ok()?;
                    Some((
                        ordinal,
                        n.core.content.as_deref().expect("chunk holds text"),
                    ))
                })
                .collect();
            chunks.sort_by_key(|(ordinal, _)| *ordinal);
            let joined: String = chunks.iter().map(|(_, c)| *c).collect();
            if text.trim().is_empty() {
                assert!(chunks.is_empty(), "a blank page mints no chunk");
                continue;
            }
            assert_eq!(joined, *text, "page {index} reads back as its chunks");
            for (ordinal, chunk) in &chunks {
                assert!(
                    chunk.chars().count() <= SIZE,
                    "page {index} chunk {ordinal}: {} chars over the declared {SIZE}",
                    chunk.chars().count()
                );
            }
        }
        let first_page_chunks = nodes
            .iter()
            .filter(|n| n.core.kind.as_str() == "doc.Chunk" && n.core.id.as_str().contains("/0/"))
            .count();
        assert!(
            first_page_chunks > 3,
            "the first page must split at the declared size, got {first_page_chunks}"
        );
    }

    fn type_split(splitter: hylla_model::Splitter, chars: usize) -> hylla_model::TypeSplit {
        hylla_model::TypeSplit {
            splitter,
            max_chars: std::num::NonZeroUsize::new(chars).expect("positive"),
        }
    }

    fn paper_type(split: hylla_model::TypeSplit) -> ArtifactTypeCover {
        ArtifactTypeCover {
            name: "paper".into(),
            covers: BTreeSet::from(["pdf".to_owned()]),
            split,
        }
    }

    /// The chunk texts of page 0 of `paper.pdf`, in chunk order.
    fn first_page_chunks(nodes: &[Node]) -> Vec<String> {
        let mut chunks: Vec<(usize, String)> = nodes
            .iter()
            .filter(|n| n.core.kind.as_str() == "doc.Chunk")
            .filter_map(|n| {
                let (page, ordinal) = n.core.id.as_str().rsplit_once("/chunk-")?;
                page.ends_with("paper.pdf/0").then(|| {
                    (
                        ordinal.parse().expect("ordinal"),
                        n.core.content.clone().expect("chunk text"),
                    )
                })
            })
            .collect();
        chunks.sort_by_key(|(ordinal, _)| *ordinal);
        chunks.into_iter().map(|(_, text)| text).collect()
    }

    /// A paper ingest under a declared type cuts its pages at the type's size
    /// on the type's line rule, and each set of chunks reads back as the page
    /// the real loader read.
    ///
    /// pdfium's text layer holds no blank line (it joins lines with one
    /// `\r\n`; `hylla-doc`'s `pdfium_reads_the_paged_fixture_line_by_line`),
    /// so on a real page `lines` and `paragraphs` cut alike; where the two
    /// rules differ is `split`'s own tests.
    #[tokio::test]
    async fn a_page_is_cut_under_the_declared_types_splitter() {
        const SIZE: usize = 40;
        let Some(loader) = crate::testing::pdfium_loader_or_skip(
            "a_page_is_cut_under_the_declared_types_splitter",
        ) else {
            return;
        };
        let bytes = hylla_test_support::pdf::paged_pdf_bytes(&[&[
            "First line of the page.",
            "Second line.",
            "Third line runs on and on.",
        ]]);
        let page = real_page_texts(loader, &bytes).await.remove(0);
        let run = |splitter: hylla_model::Splitter, id: &'static str| {
            let bytes = bytes.clone();
            async move {
                let repo = TempDir::new().expect("tempdir");
                std::fs::write(repo.path().join("paper.pdf"), &bytes).expect("write paper");
                let artifact = ArtifactRef::new(id, "main").unwrap();
                let storage = vector_store(crate::testing::dimension()).await;
                let (blobs, _bd) = blob_store();
                IngestPipeline::new(storage.clone(), Some(loader), blobs)
                    .with_content_embedding(crate::testing::split_content_embedding_runtime(SIZE))
                    .with_embedding_units(crate::testing::shipped_embedding_units())
                    .with_artifact_type(paper_type(type_split(splitter, SIZE)))
                    .ingest(
                        &utf8_root(&repo),
                        artifact.clone(),
                        Snapshot::committed(1).unwrap(),
                    )
                    .await
                    .expect("ingest the paper");
                first_page_chunks(&artifact_nodes(&storage, &artifact).await)
            }
        };
        let lines = run(hylla_model::Splitter::Lines, "github.com/me/paper-lines").await;
        let paragraphs = run(
            hylla_model::Splitter::Paragraphs,
            "github.com/me/paper-paragraphs",
        )
        .await;
        assert_eq!(lines.concat(), page);
        assert_eq!(paragraphs.concat(), page);
        // A cut at the last line break inside the size, never mid-line.
        assert_eq!(lines[0], "First line of the page.\r\nSecond line.\r\n");
        assert_eq!(paragraphs, lines);
    }

    /// The declared type's rule is the one the pipeline cuts under. On a real
    /// PDF page the two rules cut alike, so only this reaches the choice.
    #[tokio::test]
    async fn the_declared_types_splitter_reaches_the_pipeline() {
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let untyped = pipeline(storage.clone(), blobs.clone());
        assert_eq!(untyped.splitter(), hylla_model::Splitter::Lines);
        for splitter in [
            hylla_model::Splitter::Paragraphs,
            hylla_model::Splitter::Lines,
        ] {
            let typed = pipeline(storage.clone(), blobs.clone())
                .with_artifact_type(paper_type(type_split(splitter, 40)));
            assert_eq!(typed.splitter(), splitter);
        }
    }

    /// A type and an ingest that name two sizes refuse before the walk, and
    /// nothing is written; the same ingest at the type's size publishes.
    #[tokio::test]
    async fn a_split_size_the_type_does_not_declare_refuses_before_any_write() {
        let Some(loader) = crate::testing::pdfium_loader_or_skip(
            "a_split_size_the_type_does_not_declare_refuses_before_any_write",
        ) else {
            return;
        };
        let repo = TempDir::new().expect("tempdir");
        std::fs::write(
            repo.path().join("paper.pdf"),
            hylla_test_support::pdf::minimal_pdf_bytes("One page."),
        )
        .expect("write paper");
        let artifact = ArtifactRef::new("github.com/me/split-mismatch", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let (blobs, _bd) = blob_store();
        let ingest = |chars: usize| {
            IngestPipeline::new(storage.clone(), Some(loader), blobs.clone())
                .with_content_embedding(crate::testing::split_content_embedding_runtime(chars))
                .with_embedding_units(crate::testing::shipped_embedding_units())
                .with_artifact_type(paper_type(type_split(
                    hylla_model::Splitter::Paragraphs,
                    2000,
                )))
        };
        let err = ingest(120)
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect_err("120 is not the type's size");
        let IngestError::TypeSplitMismatch(refusal) = &err else {
            panic!("expected TypeSplitMismatch, got {err:?}");
        };
        assert_eq!((refusal.type_chars, refusal.ingest_chars), (2000, 120));
        assert_untouched(&storage, &artifact).await;

        ingest(2000)
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("the type's own size publishes");
    }

    /// Every row the artifact holds after an ingest.
    async fn artifact_nodes(storage: &SqliteStorage, artifact: &ArtifactRef) -> Vec<Node> {
        let mut nodes = Vec::new();
        let mut rows = storage.nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            ..Default::default()
        });
        while let Some(node) = rows.next().await {
            nodes.push(node.expect("node row"));
        }
        nodes
    }

    /// The pieces of `path` of `kind`, in byte order, as `(start, content)`.
    fn pieces_of<'a>(nodes: &'a [Node], path: &str, kind: &str) -> Vec<(u64, &'a str)> {
        let mut pieces: Vec<(u64, &str)> = nodes
            .iter()
            .filter(|n| n.core.kind.as_str() == kind)
            .filter_map(|n| {
                let l = n.core.locator.as_ref()?;
                (l.file_path == path).then(|| {
                    (
                        l.start_byte,
                        n.core.content.as_deref().expect("a piece holds its text"),
                    )
                })
            })
            .collect();
        pieces.sort_by_key(|(start, _)| *start);
        pieces
    }

    const NOTES: &str = "Plain notes, first paragraph.\n\nA second paragraph that runs \
                         long enough to need more than one piece at the size.\nLast line.\n";

    /// The paragraphs of the default ingest's `notes.txt`: each holds a line
    /// break, and no two fit in one piece at the size, so every cut falls at a
    /// blank line.
    const PARAGRAPHS: [&str; 3] = [
        "Alpha one.\nAlpha two.\n\n",
        "Beta one.\nBeta two, longer.\n\n",
        "Gamma one.\nGamma two.\n",
    ];

    /// A repo of files Hylla has no parser for, beside two bage parses
    /// (`go.mod`, `justfile`), a binary with no skip-listed extension and a
    /// private key.
    fn repo_with_unparsed_text() -> TempDir {
        let notes = PARAGRAPHS.concat();
        let repo = repo_with(&[
            ("README.md", "# Doc\n\nBody.\n"),
            ("LICENSE", "Permission is hereby granted.\n"),
            ("notes.txt", notes.as_str()),
            ("go.mod", "module example.com/demo\n\ngo 1.22\n"),
            ("justfile", "build:\n    cargo build\n"),
            (
                "server.pem",
                concat!(
                    "-----BEGIN ",
                    "PRIVATE KEY-----\nsecret\n-----END ",
                    "PRIVATE KEY-----\n"
                ),
            ),
        ]);
        std::fs::write(repo.path().join("blob.bin"), [0xff, 0xfe, 0x00, 0x01]).expect("binary");
        repo
    }

    /// With no flag, every text file Hylla has no parser for is split as plain
    /// text at blank lines and named in the report; a file that is not UTF-8
    /// and a private key are never read, and the report names each with its
    /// reason.
    #[tokio::test]
    async fn text_with_no_parser_is_plain_text_by_default_and_binaries_and_keys_are_not_read() {
        const SIZE: usize = 40;
        let repo = repo_with_unparsed_text();
        let artifact = ArtifactRef::new("github.com/me/plain-by-default", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(SIZE))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("no flag: text with no parser is split as plain text");

        let plain = report
            .plain_text
            .as_ref()
            .expect("the report names the split");
        assert_eq!(plain.files, ["LICENSE", "notes.txt"].map(Utf8PathBuf::from));
        let not_read: Vec<(String, &str)> = report
            .not_read
            .groups
            .iter()
            .flat_map(|g| {
                let reason = serde_json::to_value(g.reason).expect("reason serializes");
                let reason = reason.as_str().expect("a reason name").to_owned();
                g.files.iter().map(move |f| (reason.clone(), f.as_str()))
            })
            .collect();
        assert_eq!(
            not_read,
            [
                ("key_or_certificate".to_owned(), "server.pem"),
                ("not_text".to_owned(), "blob.bin"),
            ]
        );
        let said = report.not_read.to_string();
        for part in ["`server.pem`", "`blob.bin`", "Private key", "Not text"] {
            assert!(said.contains(part), "{part:?} missing from {said}");
        }

        let nodes = artifact_nodes(&observer, &artifact).await;
        let notes: Vec<&str> = pieces_of(&nodes, "notes.txt", "plain-text.Chunk")
            .into_iter()
            .map(|(_, c)| c)
            .collect();
        assert_eq!(notes, PARAGRAPHS, "notes.txt is cut at its blank lines");
        for node in &nodes {
            let file = node.core.locator.as_ref().map(|l| l.file_path.as_str());
            assert!(
                !matches!(file, Some("server.pem" | "blob.bin"))
                    && !node.core.name.ends_with("server.pem")
                    && !node
                        .core
                        .content
                        .as_deref()
                        .unwrap_or("")
                        .contains("secret"),
                "{} carries a file the report calls not read",
                node.core.id
            );
        }
    }

    /// A Markdown file whose text outside every section is not UTF-8 stops
    /// nothing: its sections are built, that text gives no chunk, the report
    /// names the file as not text, and every other file is built whole.
    #[tokio::test]
    async fn markdown_text_outside_every_section_not_utf8_is_named_and_stops_nothing() {
        use crate::builder::{MARKDOWN_SECTION_KIND, plain::PLAIN_TEXT_CHUNK_KIND};
        let repo = TempDir::new().expect("tempdir");
        for (name, bytes) in [
            ("README.md", &b"Caf\xe9 au lait, no heading.\n"[..]),
            ("GUIDE.md", b"Pr\xe9face.\n\n# Usage\nRun it.\n"),
            ("NOTES.md", b"Intro.\n\n# Notes\nBody.\n"),
        ] {
            std::fs::write(repo.path().join(name), bytes).expect("write fixture");
        }
        let artifact = ArtifactRef::new("github.com/me/markdown-not-text", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(400))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("one bad file never stops the repository");
        let not_text: Vec<&str> = report
            .not_read
            .groups
            .iter()
            .filter(|g| g.reason == crate::not_read::NotReadReason::NotText)
            .flat_map(|g| g.files.iter().map(|f| f.as_str()))
            .collect();
        assert_eq!(not_text, ["GUIDE.md", "README.md"], "{:?}", report.not_read);
        assert_eq!(left_out_files(&report.not_read), ["GUIDE.md", "README.md"]);

        let nodes = artifact_nodes(&observer, &artifact).await;
        let starts = |path: &str, kind: &str| -> Vec<u64> {
            let mut starts: Vec<u64> = nodes
                .iter()
                .filter(|n| n.core.kind.as_str() == kind)
                .filter_map(|n| n.core.locator.as_ref())
                .filter(|l| l.file_path == path)
                .map(|l| l.start_byte)
                .collect();
            starts.sort_unstable();
            starts
        };
        assert_eq!(starts("README.md", PLAIN_TEXT_CHUNK_KIND), [0u64; 0]);
        assert_eq!(starts("GUIDE.md", PLAIN_TEXT_CHUNK_KIND), [0u64; 0]);
        assert_eq!(
            starts("GUIDE.md", MARKDOWN_SECTION_KIND),
            [b"Pr\xe9face.\n\n".len() as u64],
            "the heading section of the file is built"
        );
        assert_eq!(
            pieces_of(&nodes, "NOTES.md", PLAIN_TEXT_CHUNK_KIND),
            [(0, "Intro.\n\n")],
            "the other file is whole"
        );
        assert_eq!(starts("NOTES.md", MARKDOWN_SECTION_KIND), [8]);
    }

    /// Every file `not_read` names, in path order.
    fn left_out_files(not_read: &crate::not_read::NotRead) -> Vec<&str> {
        let mut files: Vec<&str> = not_read
            .groups
            .iter()
            .flat_map(|g| g.files.iter().map(|f| f.as_str()))
            .collect();
        files.sort_unstable();
        files
    }

    /// A fake OpenSSH private key: real BEGIN and END lines around filler.
    /// The markers are built in pieces so no scanner takes this source for a
    /// key.
    fn fake_openssh_key() -> String {
        let begin = concat!("-----BEGIN OPENSSH ", "PRIVATE KEY-----");
        let end = concat!("-----END OPENSSH ", "PRIVATE KEY-----");
        format!("{begin}\nFAKEKEYFILLERFAKEKEYFILLER\nFAKEKEYFILLER\n{end}\n")
    }

    /// A private key whose name says nothing is known by its content and
    /// never read in: the report names it as a key, and no stored node holds
    /// any of its bytes.
    #[tokio::test]
    async fn a_private_key_with_no_telling_name_is_never_read_in() {
        let key = fake_openssh_key();
        let repo = repo_with(&[
            ("README.md", "# Doc\n\nBody.\n"),
            ("notes.txt", NOTES),
            ("deploy_key", key.as_str()),
        ]);
        let artifact = ArtifactRef::new("github.com/me/key-by-content", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(40))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("a key is left out, the rest ingests");

        let plain = report.plain_text.as_ref().expect("notes.txt is split");
        assert_eq!(plain.files, [Utf8PathBuf::from("notes.txt")]);
        let keys: Vec<&str> = report
            .not_read
            .groups
            .iter()
            .filter(|g| g.reason == crate::not_read::NotReadReason::KeyOrCertificate)
            .flat_map(|g| g.files.iter().map(|f| f.as_str()))
            .collect();
        assert_eq!(keys, ["deploy_key"], "{:?}", report.not_read);

        let nodes = artifact_nodes(&observer, &artifact).await;
        assert!(!nodes.is_empty(), "the rest of the repo ingested");
        for node in &nodes {
            let file = node.core.locator.as_ref().map(|l| l.file_path.as_str());
            let content = node.core.content.as_deref().unwrap_or("");
            assert!(
                file != Some("deploy_key")
                    && !node.core.name.contains("deploy_key")
                    && !content.contains("FAKEKEYFILLER")
                    && !content.contains("PRIVATE KEY"),
                "{} carries bytes of the key",
                node.core.id
            );
        }
    }

    /// Before the build, each plain-text file's size is asked once, and one
    /// over the limit is never read. Then its first bytes are read once: the
    /// key check and the text check share that read, and a file that is not
    /// text by them, a NUL byte included, is left out with no full read. A
    /// file longer than that head is read whole once more, and a key, a NUL
    /// byte or bytes that are not UTF-8 anywhere in it leave it out too; a
    /// shorter one is never read again. A JSONL file or an env template is
    /// read whole once, with no head read. A file of another route is not
    /// read at all. The build then reads no plain-text file the screen held:
    /// only one past the held budget is read again, so each plain-text file
    /// is read whole at most once while the budget lasts.
    #[test]
    fn the_text_screen_reads_a_head_first_and_a_binary_never_whole() {
        use std::cell::RefCell;
        use std::collections::BTreeMap;

        let big_text = "word ".repeat(2_000).into_bytes();
        // One byte, then two-byte characters: the head ends inside one.
        let wide = format!("a{}", "\u{e9}".repeat(5_000)).into_bytes();
        // A key past the head, and one whose BEGIN marker the head cuts.
        let late_key = format!("{}\n{}", "word ".repeat(2_000), fake_openssh_key()).into_bytes();
        let cut_key = format!(
            "{}\n{}",
            "x".repeat(TEXT_HEAD_BYTES - 7),
            fake_openssh_key()
        )
        .into_bytes();
        // Valid UTF-8 with a NUL byte: in the head, and past it.
        let late_nul = format!("{}\0zeroed", "word ".repeat(2_000)).into_bytes();
        let limits = TextLimits {
            max_bytes: 4 * TEXT_HEAD_BYTES as u64,
            held_budget: 12_000,
        };
        let bytes: BTreeMap<&str, Vec<u8>> = [
            ("notes.txt", b"one\n\ntwo\n".to_vec()),
            ("deploy_key", fake_openssh_key().into_bytes()),
            ("late_key", late_key),
            ("cut_key", cut_key),
            ("blob", vec![0xff, 0xfe, 0x00, 0x01]),
            ("big.bin", vec![0xff; 3 * TEXT_HEAD_BYTES]),
            ("disk.img", b"\0\0\0\0 zeroed sectors".to_vec()),
            ("late_nul.txt", late_nul),
            ("huge.log", vec![b'a'; 5 * TEXT_HEAD_BYTES]),
            ("big.txt", big_text),
            ("wide.txt", wide),
            ("rows.jsonl", b"{\"a\":1}\n".to_vec()),
            (".env.example", b"A=1\n".to_vec()),
            ("src/lib.rs", b"pub fn a() {}\n".to_vec()),
        ]
        .into_iter()
        .collect();
        let files: Vec<WalkedFile> = bytes
            .keys()
            .map(|path| WalkedFile {
                path: Utf8PathBuf::from(*path),
                route: crate::router::route(Utf8Path::new(path))
                    .expect("every fixture has a route"),
            })
            .collect();
        let sizes: RefCell<BTreeMap<String, usize>> = RefCell::default();
        let heads: RefCell<BTreeMap<String, usize>> = RefCell::default();
        let wholes: RefCell<BTreeMap<String, usize>> = RefCell::default();
        let size_of = |path: &Utf8Path| -> std::io::Result<u64> {
            *sizes.borrow_mut().entry(path.to_string()).or_default() += 1;
            Ok(bytes[path.as_str()].len() as u64)
        };
        let read_head = |path: &Utf8Path, limit: usize| -> std::io::Result<Vec<u8>> {
            *heads.borrow_mut().entry(path.to_string()).or_default() += 1;
            let all = &bytes[path.as_str()];
            Ok(all[..all.len().min(limit)].to_vec())
        };
        let read = |path: &Utf8Path| -> std::io::Result<Vec<u8>> {
            *wholes.borrow_mut().entry(path.to_string()).or_default() += 1;
            Ok(bytes[path.as_str()].clone())
        };
        let size = crate::split::SplitSize::checked_against_cap(
            std::num::NonZeroUsize::new(40).expect("positive"),
            1_000,
        )
        .expect("under the cap");

        let screen = screen_text_routes(files, size_of, read_head, read, size, limits)
            .expect("every read succeeds");

        let counted = |paths: &[(&str, usize)]| -> BTreeMap<String, usize> {
            paths.iter().map(|(p, n)| ((*p).to_owned(), *n)).collect()
        };
        let plain_text = [
            "big.bin",
            "big.txt",
            "blob",
            "cut_key",
            "deploy_key",
            "disk.img",
            "huge.log",
            "late_key",
            "late_nul.txt",
            "notes.txt",
            "wide.txt",
        ];
        assert_eq!(
            sizes.take(),
            counted(&plain_text.map(|p| (p, 1))),
            "each plain-text file's size is asked once, no other route's"
        );
        assert_eq!(
            heads.take(),
            counted(
                &plain_text
                    .map(|p| (p, 1))
                    .into_iter()
                    .filter(|(p, _)| *p != "huge.log")
                    .collect::<Vec<_>>()
            ),
            "each plain-text file's head is read once, none over the limit, no other route's"
        );
        assert_eq!(
            wholes.take(),
            counted(&[
                (".env.example", 1),
                ("big.txt", 1),
                ("cut_key", 1),
                ("late_key", 1),
                ("late_nul.txt", 1),
                ("rows.jsonl", 1),
                ("wide.txt", 1),
            ]),
            "a plain-text file longer than its head is read whole, once, big.bin, disk.img \
             and huge.log never; a JSONL file and an env template once"
        );
        use crate::not_read::NotReadReason::{KeyOrCertificate, NotText, OverSizeLimit};
        assert_eq!(
            screen.left_out,
            [
                (NotText, Utf8PathBuf::from("big.bin")),
                (NotText, Utf8PathBuf::from("blob")),
                (KeyOrCertificate, Utf8PathBuf::from("cut_key")),
                (KeyOrCertificate, Utf8PathBuf::from("deploy_key")),
                (NotText, Utf8PathBuf::from("disk.img")),
                (OverSizeLimit, Utf8PathBuf::from("huge.log")),
                (KeyOrCertificate, Utf8PathBuf::from("late_key")),
                (NotText, Utf8PathBuf::from("late_nul.txt")),
            ]
        );
        let kept: Vec<&str> = screen.kept.iter().map(|f| f.path.as_str()).collect();
        assert_eq!(
            kept,
            [
                ".env.example",
                "big.txt",
                "notes.txt",
                "rows.jsonl",
                "src/lib.rs",
                "wide.txt"
            ]
        );
        assert!(screen.failures.is_empty(), "{:?}", screen.failures);
        // The held budget takes big.txt and notes.txt; wide.txt is past it.
        let held: Vec<(&str, bool)> = screen
            .kept
            .iter()
            .zip(&screen.held)
            .map(|(file, held)| {
                if let Some(src) = held {
                    assert_eq!(src, &bytes[file.path.as_str()], "{}", file.path);
                }
                (file.path.as_str(), held.is_some())
            })
            .collect();
        assert_eq!(
            held,
            [
                (".env.example", false),
                ("big.txt", true),
                ("notes.txt", true),
                ("rows.jsonl", false),
                ("src/lib.rs", false),
                ("wide.txt", false),
            ]
        );

        // The build: held bytes go to the runner unread; only wide.txt, past
        // the budget, is read again, and every plain-text file reaches the
        // runner with its bytes.
        for (file, held) in screen.kept.iter().zip(screen.held) {
            let src = build_bytes(file, held, size_of, read, limits.max_bytes)
                .expect("nothing changed since the screen");
            assert_eq!(
                src.is_some(),
                file.route == Route::PlainText,
                "{}",
                file.path
            );
        }
        assert_eq!(
            sizes.take(),
            counted(&[("wide.txt", 1)]),
            "only the file past the budget is asked again"
        );
        assert_eq!(
            wholes.take(),
            counted(&[("wide.txt", 1)]),
            "the build reads no held plain-text file again"
        );
    }

    /// A plain-text file the build reads again is checked again on the bytes
    /// it builds: one that grew past the limit, holds a key or a NUL byte
    /// now refuses, and one over the limit by its size is never read.
    #[test]
    fn a_plain_text_file_read_again_is_checked_again() {
        use std::cell::Cell;
        let max_bytes = 64;
        let cases: [(&str, u64, Vec<u8>, Option<crate::not_read::NotReadReason>); 5] = [
            ("unchanged", 9, b"one\ntwo\n".to_vec(), None),
            (
                "over the limit by size",
                max_bytes + 1,
                Vec::new(),
                Some(crate::not_read::NotReadReason::OverSizeLimit),
            ),
            (
                "grew past the limit",
                9,
                vec![b'a'; 65],
                Some(crate::not_read::NotReadReason::OverSizeLimit),
            ),
            (
                "now holds a key",
                9,
                fake_openssh_key().into_bytes(),
                Some(crate::not_read::NotReadReason::KeyOrCertificate),
            ),
            (
                "now holds a NUL",
                9,
                b"one\0two".to_vec(),
                Some(crate::not_read::NotReadReason::NotText),
            ),
        ];
        for (case, size, src, refused) in cases {
            let reads = Cell::new(0);
            let got = reread_plain_text(
                Utf8Path::new("notes.txt"),
                |_| Ok(size),
                |_| {
                    reads.set(reads.get() + 1);
                    Ok(src.clone())
                },
                max_bytes,
            );
            match (refused, got) {
                (None, Ok(built)) => assert_eq!(built, src, "{case}"),
                (Some(reason), Err(error)) => {
                    assert_eq!(error.kind(), std::io::ErrorKind::InvalidData, "{case}");
                    assert!(
                        error.to_string().contains(reason.label()),
                        "{case}: {error}"
                    );
                    assert!(
                        error.to_string().contains("run the ingest again"),
                        "{case}: {error}"
                    );
                }
                (want, got) => panic!("{case}: wanted {want:?}, got {got:?}"),
            }
            assert_eq!(
                reads.get(),
                usize::from(size <= max_bytes),
                "{case}: a file over the limit by its size is never read"
            );
        }
    }

    /// By default, every text file with no parser is split at the declared
    /// size into labelled pieces that tile it byte for byte and are embedded,
    /// the report warns loudly and names the splitter version and size, and a
    /// `.jsonl` file lands one record per line.
    #[tokio::test]
    async fn plain_text_splits_labels_embeds_and_warns() {
        const SIZE: usize = 40;
        let license = "Permission is hereby granted, free of charge, to any person \
                       obtaining a copy of this software.\n";
        let rows = "{\"id\":1,\"text\":\"one\"}\n{\"id\":2,\"text\":\"two\"}\n";
        let repo = repo_with(&[
            ("README.md", "# Doc\n\nBody.\n"),
            ("notes.txt", NOTES),
            ("LICENSE", license),
            ("data/rows.jsonl", rows),
        ]);
        let artifact = ArtifactRef::new("github.com/me/plain-text", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(SIZE))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("the default ingests the text files");

        let plain = report
            .plain_text
            .as_ref()
            .expect("the report names the split");
        assert_eq!(
            plain.files,
            [Utf8PathBuf::from("LICENSE"), Utf8PathBuf::from("notes.txt")]
        );
        assert_eq!(
            (
                plain.label.as_str(),
                plain.size_chars,
                plain.splitter_version
            ),
            ("plain-text", SIZE, crate::split::SPLITTER_VERSION)
        );
        assert!(
            plain.warning.starts_with("WEAKER RESULT"),
            "{}",
            plain.warning
        );

        let nodes = artifact_nodes(&observer, &artifact).await;
        for (path, body) in [("notes.txt", NOTES), ("LICENSE", license)] {
            let pieces = pieces_of(&nodes, path, "plain-text.Chunk");
            assert!(pieces.len() > 1, "{path} splits at {SIZE}: {pieces:?}");
            let joined: String = pieces.iter().map(|(_, c)| *c).collect();
            assert_eq!(joined, body, "{path} reads back as its pieces");
            assert!(
                pieces.iter().all(|(_, c)| c.chars().count() <= SIZE),
                "{path}: a piece over {SIZE}"
            );
            assert!(
                nodes
                    .iter()
                    .any(|n| n.core.kind.as_str() == "plain-text.File" && n.core.name == path),
                "{path} has its labelled file node"
            );
        }
        let records = pieces_of(&nodes, "data/rows.jsonl", "jsonl.Record");
        assert_eq!(
            records.iter().map(|(_, c)| *c).collect::<Vec<_>>(),
            [
                "{\"id\":1,\"text\":\"one\"}\n",
                "{\"id\":2,\"text\":\"two\"}\n"
            ]
        );

        // Read the vectors back rather than trusting a count: every piece and
        // record carries one.
        let hits = Storage::vector(&observer)
            .expect("vector capability")
            .top_k(
                &crate::testing::expected_vector(),
                NonZeroU32::new(10_000).unwrap(),
                Some(&Scope::Artifact(artifact.clone())),
            )
            .await
            .expect("vector probe");
        let embedded: BTreeSet<&str> = hits.iter().map(|h| h.id.as_str()).collect();
        for node in nodes
            .iter()
            .filter(|n| matches!(n.core.kind.as_str(), "plain-text.Chunk" | "jsonl.Record"))
        {
            assert!(
                embedded.contains(node.core.id.as_str()),
                "{} carries no vector",
                node.core.id
            );
        }

        // The label is a field on every plain-text node as storage returns
        // it, and on the artifact; no other node carries one.
        let label = hylla_model::SplitLabel {
            label: "plain-text".into(),
            splitter_version: crate::split::SPLITTER_VERSION,
            size_chars: SIZE as u64,
        };
        for node in &nodes {
            let owed = node.core.kind.starts_with("plain-text.").then_some(&label);
            assert_eq!(node.core.split_label.as_ref(), owed, "{}", node.core.id);
        }
        assert_eq!(
            Storage::get_artifact(&observer, &artifact)
                .await
                .expect("the artifact row")
                .split_label,
            Some(label)
        );
    }

    /// An env template ingests by its own declared rule, one
    /// entry per variable, beside a `.env` that is never read.
    /// And the artifact's label follows the latest ingest: one that splits
    /// nothing as plain text clears it.
    #[tokio::test]
    async fn an_env_template_ingests_and_the_artifact_label_follows_the_latest_ingest() {
        const SIZE: usize = 40;
        let repo = repo_with(&[
            ("README.md", "# Doc\n\nBody.\n"),
            ("notes.txt", NOTES),
            (".env.example", "# Where the API lives\nAPI_URL=\n"),
            (".env", "API_URL=https://secret.example\n"),
        ]);
        let artifact = ArtifactRef::new("github.com/me/env-template", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let pipeline = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(SIZE))
            .with_embedding_units(crate::testing::shipped_embedding_units());

        let report = pipeline
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("an env template has a declared route");
        let nodes = artifact_nodes(&observer, &artifact).await;
        assert_eq!(
            pieces_of(&nodes, ".env.example", "dotenv.Variable"),
            [(0, "# Where the API lives\nAPI_URL=\n")]
        );
        assert!(
            nodes
                .iter()
                .any(|n| n.core.kind.as_str() == "dotenv.File" && n.core.name == ".env.example")
        );
        for node in &nodes {
            assert!(
                !node
                    .core
                    .content
                    .as_deref()
                    .unwrap_or("")
                    .contains("secret")
                    && node.core.name != ".env"
                    && node
                        .core
                        .locator
                        .as_ref()
                        .is_none_or(|l| l.file_path != ".env"),
                "{} carries the .env",
                node.core.id
            );
        }
        assert!(
            report.not_read.groups.iter().any(|g| g.reason
                == crate::not_read::NotReadReason::NeverIngested
                && g.files == [Utf8PathBuf::from(".env")]),
            "the .env is named as never ingested: {:?}",
            report.not_read
        );
        assert!(
            Storage::get_artifact(&observer, &artifact)
                .await
                .expect("the artifact row")
                .split_label
                .is_some(),
            "the first ingest split notes.txt"
        );

        std::fs::remove_file(repo.path().join("notes.txt")).expect("remove notes.txt");
        let report = pipeline
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(2).unwrap(),
            )
            .await
            .expect("the second ingest splits nothing");
        assert_eq!(report.plain_text, None);
        assert_eq!(
            Storage::get_artifact(&observer, &artifact)
                .await
                .expect("the artifact row")
                .split_label,
            None,
            "an ingest that split nothing leaves the artifact unlabelled"
        );
    }

    /// `.jsonl` is a declared file rule, not the plain-text route: it ingests
    /// one record per line, and the report owes no plain-text warning.
    #[tokio::test]
    async fn a_jsonl_file_ingests_by_its_own_rule() {
        let repo = repo_with(&[("rows.jsonl", "{\"a\":1}\r\n[true]\n")]);
        let artifact = ArtifactRef::new("github.com/me/jsonl-only", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = embedding_pipeline(storage, blobs)
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("jsonl has a declared route");
        assert_eq!(report.plain_text, None);
        let nodes = artifact_nodes(&observer, &artifact).await;
        assert_eq!(
            pieces_of(&nodes, "rows.jsonl", "jsonl.Record")
                .iter()
                .map(|(_, c)| *c)
                .collect::<Vec<_>>(),
            ["{\"a\":1}\r\n", "[true]\n"]
        );
    }

    /// A text-route file that is not what its route builds refuses the whole
    /// ingest before any write, and every such file is named, not just the
    /// first: a `.jsonl` that is not UTF-8 is not text, and a `.jsonl` line that is
    /// not one JSON value names its line.
    #[tokio::test]
    async fn a_text_route_file_that_is_not_what_its_route_says_refuses_before_any_write() {
        let key = fake_openssh_key();
        let dir = repo_with(&[
            ("notes.txt", NOTES),
            ("rows.jsonl", "{\"a\":1}\n{\"b\":\n"),
            ("deploy_key", key.as_str()),
        ]);
        std::fs::write(dir.path().join("bad.jsonl"), b"PK\x03\x04\xff\xfe\x00").expect("zip");
        let artifact = ArtifactRef::new("github.com/me/bad-text", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let err = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(40))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&dir),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect_err("bad.jsonl is not text and rows.jsonl is broken");
        let IngestError::TextRoute(refusal) = &err else {
            panic!("expected TextRoute, got {err:?}");
        };
        assert_eq!(refusal.failures.len(), 2, "{refusal}");
        assert!(matches!(
            &refusal.failures[0],
            crate::builder::plain::TextRouteError::NotText { path, .. } if path == "bad.jsonl"
        ));
        assert!(matches!(
            &refusal.failures[1],
            crate::builder::plain::TextRouteError::NotJsonLine { path, line: 2, .. }
                if path == "rows.jsonl"
        ));
        assert_eq!(
            left_out_files(&refusal.not_read),
            ["deploy_key"],
            "the refusal names what was left out"
        );
        let text = err.to_string();
        for part in [
            "Nothing was ingested",
            "bad.jsonl",
            "rows.jsonl line 2",
            "`deploy_key`",
        ] {
            assert!(text.contains(part), "{part:?} missing from {text}");
        }
        assert_untouched(&observer, &artifact).await;
    }

    /// An env template with a line that is not a variable refuses the whole
    /// ingest before any write, naming the line.
    #[tokio::test]
    async fn an_env_template_that_is_not_one_refuses_before_any_write() {
        let dir = repo_with(&[
            ("notes.md", "# Notes\n"),
            (".env.example", "A=1\nMY KEY=2\n"),
        ]);
        let artifact = ArtifactRef::new("github.com/me/bad-env-template", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let err = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(40))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&dir),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect_err("line 2 is not a variable");
        let IngestError::TextRoute(refusal) = &err else {
            panic!("expected TextRoute, got {err:?}");
        };
        assert!(
            matches!(
                refusal.failures.as_slice(),
                [crate::builder::plain::TextRouteError::NotEnvLine { path, line: 2, .. }]
                    if path == ".env.example"
            ),
            "{refusal}"
        );
        assert_untouched(&observer, &artifact).await;
    }

    /// The open nodes of `artifact` as `(id, byte bounds)`, sorted, and the
    /// open edges, each checked to join two open nodes.
    async fn open_shape(
        storage: &SqliteStorage,
        artifact: &ArtifactRef,
    ) -> Vec<(String, Option<(u64, u64)>)> {
        let nodes = artifact_nodes(storage, artifact).await;
        let ids: HashSet<String> = nodes.iter().map(|n| n.core.id.to_string()).collect();
        let mut rows = storage.edges(hylla_model::EdgeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            ..Default::default()
        });
        while let Some(edge) = rows.next().await {
            let edge = edge.expect("edge row");
            for end in [&edge.from, &edge.to] {
                assert!(
                    ids.contains(&end.to_string()),
                    "edge {} -> {} names {end}, which is not an open node",
                    edge.from,
                    edge.to
                );
            }
        }
        let mut shape: Vec<(String, Option<(u64, u64)>)> = nodes
            .iter()
            .map(|n| {
                let bounds = n.core.locator.as_ref().map(|l| (l.start_byte, l.end_byte));
                (n.core.id.to_string(), bounds)
            })
            .collect();
        shape.sort();
        shape
    }

    /// A structure-only ingest and an embedded one of the same file under the
    /// same setting cut it the same way, so a structure-only graph enriched
    /// later holds the nodes an embedded one would: plain text, a code unit
    /// and a Markdown section over the size each become the same pieces, with
    /// the same ids and bounds. The same file at a size above it stays whole,
    /// so each case shows a cut.
    #[tokio::test]
    async fn structure_only_and_embedded_ingests_cut_every_file_the_same() {
        const SIZE: usize = 40;
        let size = std::num::NonZeroUsize::new(SIZE).unwrap();
        let whole = std::num::NonZeroUsize::new(100_000).unwrap();
        let cases = [
            ("plain text", "notes.txt", NOTES),
            (
                "code unit",
                "lib.rs",
                "fn long() -> i32 {\n    let first = 1;\n    let second = 2;\n    \
                 let third = 3;\n    first + second + third\n}\n",
            ),
            (
                "markdown section",
                "notes.md",
                "# Notes\n\nA first paragraph that runs past the size.\n\n\
                 A second paragraph that runs past it too.\n",
            ),
        ];
        for (case, path, body) in cases {
            let repo = repo_with(&[(path, body)]);
            let artifact = ArtifactRef::new("github.com/me/split-parity", "main").unwrap();
            let mut shapes = Vec::new();
            for (run, structural, chars) in [
                ("structure-only", true, size),
                ("embedded", false, size),
                ("structure-only above the size", true, whole),
            ] {
                let storage = embedding_store().await;
                let observer = storage.clone();
                let (blobs, _bd) = blob_store();
                let base = pipeline(storage, blobs)
                    .with_embedding_units(crate::testing::shipped_embedding_units());
                let pipeline = if structural {
                    base.with_structural_only().with_split_size(chars)
                } else {
                    base.with_content_embedding(crate::testing::split_content_embedding_runtime(
                        chars.get(),
                    ))
                };
                pipeline
                    .ingest(
                        &utf8_root(&repo),
                        artifact.clone(),
                        Snapshot::committed(1).unwrap(),
                    )
                    .await
                    .unwrap_or_else(|e| panic!("{case}, {run}: {e}"));
                shapes.push(open_shape(&observer, &artifact).await);
            }
            let [structural, embedded, uncut] = shapes.as_slice() else {
                unreachable!("three runs");
            };
            assert_eq!(structural, embedded, "{case}");
            assert!(
                structural.len() > uncut.len(),
                "{case}: nothing was cut at {SIZE}, so this proves nothing: {structural:?}"
            );
        }
    }

    /// A structure-only graph made at a larger size, as every one made
    /// before structure-only ingests cut, is brought in line by its next
    /// ingest: the whole node closes, the pieces open, and no open edge names
    /// a closed node.
    #[tokio::test]
    async fn a_structure_only_graph_cut_at_a_new_size_closes_the_whole_and_opens_the_pieces() {
        let body = "fn long() -> i32 {\n    let first = 1;\n    let second = 2;\n    \
                    let third = 3;\n    first + second + third\n}\n";
        let repo = repo_with(&[("lib.rs", body), ("notes.md", "# Notes\n\nShort.\n")]);
        let artifact = ArtifactRef::new("github.com/me/split-later", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let (later_blobs, _ld) = blob_store();
        let at = |chars: usize, blobs: FsBlobStore| {
            pipeline(storage.clone(), blobs)
                .with_embedding_units(crate::testing::shipped_embedding_units())
                .with_structural_only()
                .with_split_size(std::num::NonZeroUsize::new(chars).unwrap())
        };
        at(100_000, blobs)
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("the first ingest keeps the unit whole");
        let before = open_shape(&observer, &artifact).await;
        at(40, later_blobs)
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(2).unwrap(),
            )
            .await
            .expect("the next ingest cuts it");
        let after = open_shape(&observer, &artifact).await;

        let fresh_storage = embedding_store().await;
        let fresh_observer = fresh_storage.clone();
        let (fresh_blobs, _fd) = blob_store();
        pipeline(fresh_storage, fresh_blobs)
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .with_structural_only()
            .with_split_size(std::num::NonZeroUsize::new(40).unwrap())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("a fresh ingest at the new size");
        assert_eq!(
            after,
            open_shape(&fresh_observer, &artifact).await,
            "the re-cut graph is the one a fresh ingest at that size makes"
        );
        let ids = |shape: &[(String, Option<(u64, u64)>)]| -> HashSet<String> {
            shape.iter().map(|(id, _)| id.clone()).collect()
        };
        let closed: Vec<String> = ids(&before).difference(&ids(&after)).cloned().collect();
        let opened: Vec<String> = ids(&after).difference(&ids(&before)).cloned().collect();
        assert_eq!(closed.len(), 1, "one whole unit closes: {closed:?}");
        assert!(
            opened.len() > 1
                && opened
                    .iter()
                    .all(|piece| piece.starts_with(&format!("{}_", closed[0]))),
            "its pieces open in its place: {closed:?} -> {opened:?}"
        );
    }

    /// A structure-only ingest takes the plain-text split like any other: a
    /// LICENSE-like file with no parser is cut at the shipped size when the
    /// user set none, and nothing refuses for want of a size.
    #[tokio::test]
    async fn a_structure_only_ingest_splits_plain_text_at_the_shipped_size() {
        let repo = repo_with(&[(
            "LICENSE",
            "Permission is hereby granted, free of charge, to any person.\n",
        )]);
        let artifact = ArtifactRef::new("github.com/me/structural-license", "main").unwrap();
        let storage = embedding_store().await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage, blobs)
            .with_structural_only()
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("a structure-only ingest of plain text publishes");
        let plain = report
            .plain_text
            .as_ref()
            .expect("LICENSE took the plain-text split");
        assert_eq!(plain.files, [Utf8PathBuf::from("LICENSE")]);
        assert_eq!(
            plain.size_chars,
            crate::content_runtime::shipped_split_chars().get(),
            "the shipped size applies when the user set none"
        );
        assert_eq!(plain.size_chars, 4000, "the shipped definition's size");
        assert!(
            artifact_nodes(&observer, &artifact)
                .await
                .iter()
                .any(|n| n.core.kind.as_str() == "plain-text.Chunk"),
            "LICENSE is published as plain text"
        );
    }

    /// Every `*.env` file is left out like `.env`, in any case spelling and
    /// under the plain-text route: the ingest goes on, no node
    /// carries its bytes, and the report names each one as never ingested.
    #[tokio::test]
    async fn plain_text_never_ingests_an_env_file() {
        let repo = repo_with(&[
            ("notes.txt", NOTES),
            ("prod.env", "API_KEY=secret\n"),
            ("svc/app.ENV", "DB_PASSWORD=secret\n"),
        ]);
        let artifact = ArtifactRef::new("github.com/me/env-file", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(40))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("an env file is left out, never a refusal");
        let nodes = artifact_nodes(&observer, &artifact).await;
        assert!(!nodes.is_empty(), "notes.txt was ingested");
        for node in &nodes {
            let file = node.core.locator.as_ref().map(|l| l.file_path.as_str());
            assert!(
                !node
                    .core
                    .content
                    .as_deref()
                    .unwrap_or("")
                    .contains("secret")
                    && !matches!(file, Some("prod.env" | "svc/app.ENV")),
                "{} carries an env file",
                node.core.id
            );
        }
        let never: Vec<&Utf8PathBuf> = report
            .not_read
            .groups
            .iter()
            .filter(|g| g.reason == crate::not_read::NotReadReason::NeverIngested)
            .flat_map(|g| &g.files)
            .collect();
        assert_eq!(
            never,
            [
                &Utf8PathBuf::from("prod.env"),
                &Utf8PathBuf::from("svc/app.ENV")
            ],
            "{:?}",
            report.not_read
        );
    }

    /// The env-file rule covers every route, the surface readers included: a
    /// `Dockerfile.<suffix>` name whose suffix is `env` is still a `*.env`
    /// file, so no node may carry it, and the report's "never ingested" must
    /// be true of the graph.
    #[tokio::test]
    async fn a_surface_reader_never_ingests_a_star_env_file() {
        let repo = repo_with(&[
            ("notes.txt", NOTES),
            ("Dockerfile.env", "FROM scratch\nENV API_KEY=secret\n"),
        ]);
        let artifact = ArtifactRef::new("github.com/me/env-surface", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(40))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("an env file is left out, never a refusal");
        assert!(
            report
                .not_read
                .groups
                .iter()
                .filter(|g| g.reason == crate::not_read::NotReadReason::NeverIngested)
                .any(|g| g.files.iter().any(|f| f == "Dockerfile.env")),
            "{:?}",
            report.not_read
        );
        for node in artifact_nodes(&observer, &artifact).await {
            let file = node.core.locator.as_ref().map(|l| l.file_path.as_str());
            assert!(
                file != Some("Dockerfile.env")
                    && !node
                        .core
                        .content
                        .as_deref()
                        .unwrap_or("")
                        .contains("secret"),
                "{} ({}) carries Dockerfile.env, which the report calls never ingested",
                node.core.id,
                node.core.kind
            );
        }
    }

    /// Every `.env.<suffix>` file is left out like `.env`, in any case
    /// spelling, whatever route its suffix would take and on every reader,
    /// the workflow surface included; `.env.example` alone is read, by its own
    /// route. The report's "never ingested" names each one and is true of the
    /// graph.
    #[tokio::test]
    async fn every_dot_env_suffix_file_is_never_ingested_but_the_template() {
        let env_files = [
            ".env.json",
            ".env.local",
            ".github/workflows/.env.yml",
            "Dockerfile.env",
            "web/.ENV.Production",
        ];
        let mut files = vec![("notes.txt", NOTES), (".env.example", "API_URL=\n")];
        files.extend(
            env_files
                .iter()
                .map(|p| (*p, "{\"API_KEY\": \"secret\"}\n")),
        );
        let repo = repo_with(&files);
        let artifact = ArtifactRef::new("github.com/me/env-suffix", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let report = pipeline(storage, blobs)
            .with_content_embedding(crate::testing::split_content_embedding_runtime(40))
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(
                &utf8_root(&repo),
                artifact.clone(),
                Snapshot::committed(1).unwrap(),
            )
            .await
            .expect("an env file is left out, never a refusal");

        let mut never: Vec<&str> = report
            .not_read
            .groups
            .iter()
            .filter(|g| g.reason == crate::not_read::NotReadReason::NeverIngested)
            .flat_map(|g| g.files.iter().map(|f| f.as_str()))
            .collect();
        never.sort_unstable();
        let mut expected = env_files.to_vec();
        expected.sort_unstable();
        assert_eq!(never, expected, "{:?}", report.not_read);

        let nodes = artifact_nodes(&observer, &artifact).await;
        for node in &nodes {
            let file = node.core.locator.as_ref().map(|l| l.file_path.as_str());
            assert!(
                file.is_none_or(|f| !env_files.contains(&f))
                    && !node
                        .core
                        .content
                        .as_deref()
                        .unwrap_or("")
                        .contains("secret"),
                "{} ({}) carries an env file",
                node.core.id,
                node.core.kind
            );
        }
        assert!(
            nodes
                .iter()
                .any(|n| n.core.kind.as_str() == "dotenv.File" && n.core.name == ".env.example"),
            "the env template is read"
        );
    }

    /// An env file named as the ingest root is never read either: its path
    /// relative to itself is empty, so a name check on the walked path alone
    /// cannot see it, and under the plain-text route its bytes would reach
    /// the embedding provider before anything refuses.
    #[tokio::test]
    async fn an_env_file_given_as_the_ingest_root_is_never_read() {
        let repo = repo_with(&[(".env.local", "API_KEY=secret\n")]);
        let root = utf8_root(&repo).join(".env.local");
        let artifact = ArtifactRef::new("github.com/me/env-root", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let (runtime, calls) = crate::testing::counting_text_embedding_runtime(
            crate::testing::MODEL,
            8_192,
            hylla_llm::FallbackPolicy::Split,
        );
        let runtime = runtime
            .with_split_size(std::num::NonZeroUsize::new(40).unwrap())
            .unwrap();
        let result = pipeline(storage, blobs)
            .with_content_embedding(runtime)
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await;
        let calls = calls.load(std::sync::atomic::Ordering::SeqCst);
        assert_eq!(
            calls, 0,
            "the env file's bytes reached the embedding provider: {result:?}"
        );
        assert!(
            matches!(&result, Err(IngestError::RootNotADirectory { repo }) if *repo == root),
            "a file root is refused by name before anything reads it: {result:?}"
        );
        for node in artifact_nodes(&observer, &artifact).await {
            assert!(
                !node
                    .core
                    .content
                    .as_deref()
                    .unwrap_or("")
                    .contains("secret"),
                "{} ({}) carries the env file's bytes",
                node.core.id,
                node.core.kind
            );
        }
    }

    /// A root reached through a symlink is judged by what it resolves to: a
    /// link with an ordinary name onto an env file is still a file root.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_root_linked_onto_an_env_file_is_never_read() {
        let repo = repo_with(&[(".env.production", "API_KEY=secret\n")]);
        let root = utf8_root(&repo).join("checkout");
        std::os::unix::fs::symlink(".env.production", &root).expect("link the root");
        let artifact = ArtifactRef::new("github.com/me/env-link-root", "main").unwrap();
        let storage = vector_store(crate::testing::dimension()).await;
        let observer = storage.clone();
        let (blobs, _bd) = blob_store();
        let (runtime, calls) = crate::testing::counting_text_embedding_runtime(
            crate::testing::MODEL,
            8_192,
            hylla_llm::FallbackPolicy::Split,
        );
        let runtime = runtime
            .with_split_size(std::num::NonZeroUsize::new(40).unwrap())
            .unwrap();
        let result = pipeline(storage, blobs)
            .with_content_embedding(runtime)
            .with_embedding_units(crate::testing::shipped_embedding_units())
            .ingest(&root, artifact.clone(), Snapshot::committed(1).unwrap())
            .await;
        assert_eq!(calls.load(std::sync::atomic::Ordering::SeqCst), 0);
        assert!(
            matches!(&result, Err(IngestError::RootNotADirectory { repo }) if *repo == root),
            "{result:?}"
        );
        assert!(artifact_nodes(&observer, &artifact).await.is_empty());
    }

    /// Which prior rows a branch ingest closes as packages no lock file
    /// states: open `deps.Package` rows only, matched by kind, less the
    /// packages any lock file states now and every package of an ecosystem
    /// whose lock file the reader refused. A row whose id has the ecosystem
    /// form a registry pin no longer gets is closed when the pin is stated
    /// under its registry identity: a store holds one form after a re-ingest.
    #[test]
    fn vanished_packages_names_open_unstated_packages_of_read_ecosystems() {
        let art = ArtifactRef::new("example/pkgs", "main").expect("artifact");
        let row = |id: NodeId, kind: String, open: bool| {
            let window = hylla_model::SnapshotWindow::open(Snapshot::new(1));
            Node {
                core: hylla_model::NodeCore {
                    id,
                    scope: Scope::Artifact(art.clone()),
                    kind: kind.into(),
                    name: "row".into(),
                    locator: None,
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: if open {
                    window
                } else {
                    window.close(Snapshot::new(2)).expect("close")
                },
                enrichment: None,
                position: None,
            }
        };
        let package = |eco: &str, name: &str, version: &str, open: bool| {
            let pin = hylla_deps::LockedDep {
                package: name.to_owned(),
                version: version.to_owned(),
                source: hylla_deps::LockSource::Registry(hylla_deps::RegistryId::Assumed),
                checksums: Vec::new(),
            };
            row(
                hylla_deps::dep_package_id(&art, eco, &pin),
                format!("{}.{eco}", hylla_deps::DEP_PACKAGE_KIND),
                open,
            )
        };
        let ecosystem_form = |eco: &str, name: &str, version: &str| {
            row(
                hylla_model::NodeIdBuilder::new(&art)
                    .segment(hylla_deps::DEP_PACKAGE_SEGMENT)
                    .segment(eco)
                    .segment(name)
                    .segment(version)
                    .build(),
                format!("{}.{eco}", hylla_deps::DEP_PACKAGE_KIND),
                true,
            )
        };
        let serde = || package("cargo", "serde", "1.0.1", true);
        let itoa = || package("cargo", "itoa", "1.0.0", true);
        let tokio = || package("cargo", "tokio", "1.0.0", true);
        let left_pad = || package("npm", "left-pad", "1.3.0", true);
        let tracked_file = || {
            row(
                hylla_model::NodeIdBuilder::new(&art)
                    .segment("deps-package/README.md")
                    .build(),
                "doc.Markdown".to_owned(),
                true,
            )
        };
        /// A case: its name, the prior rows, the rows this ingest states, the
        /// unread ecosystems and the id paths named.
        type Case = (
            &'static str,
            Vec<Node>,
            Vec<Node>,
            &'static [&'static str],
            &'static [&'static str],
        );
        let cases: [Case; 8] = [
            (
                "a package stated again",
                vec![serde()],
                vec![serde()],
                &[],
                &[],
            ),
            (
                "a package no lock states",
                vec![itoa()],
                vec![],
                &[],
                &["deps-package/crates.io/itoa@1.0.0"],
            ),
            (
                "a closed prior row",
                vec![package("cargo", "itoa", "1.0.0", false)],
                vec![],
                &[],
                &[],
            ),
            (
                "another kind under the package segment",
                vec![tracked_file()],
                vec![],
                &[],
                &[],
            ),
            (
                "two lock files state the union",
                vec![serde(), tokio(), left_pad()],
                vec![serde(), left_pad()],
                &[],
                &["deps-package/crates.io/tokio@1.0.0"],
            ),
            (
                "an ecosystem whose lock file the reader refused",
                vec![itoa(), left_pad()],
                vec![],
                &["cargo"],
                &["deps-package/npmjs.org/left-pad@1.3.0"],
            ),
            (
                "an ecosystem-form row of a pin now stated by its registry identity",
                vec![ecosystem_form("cargo", "itoa", "1.0.0")],
                vec![itoa()],
                &[],
                &["deps-package/cargo/itoa/1.0.0"],
            ),
            (
                "both forms of one pin, the registry identity stated",
                vec![ecosystem_form("cargo", "serde", "1.0.1"), serde()],
                vec![serde()],
                &[],
                &["deps-package/cargo/serde/1.0.1"],
            ),
        ];
        let mut got = Vec::new();
        let mut want = Vec::new();
        for (case, prior, now, unread, expected) in cases {
            let prior: HashMap<NodeId, Node> = prior
                .into_iter()
                .map(|node| (node.core.id.clone(), node))
                .collect();
            let unread: BTreeSet<&str> = unread.iter().copied().collect();
            got.push((case, vanished_packages(&art, &prior, &now, &unread)));
            want.push((case, expected.iter().map(Utf8PathBuf::from).collect()));
        }
        assert_eq!(got, want);
    }

    /// A split unit's name moves to the head piece: inside it for a
    /// declaration that spells its own name, and before it for a function
    /// bound to a name, which a server places at that name. No other piece
    /// names anything.
    #[tokio::test]
    async fn a_split_units_name_stands_on_its_head_piece() {
        let body = "  step();\n".repeat(12);
        let rows = [
            (
                "named inside its bytes",
                format!("export function wide() {{\n{body}}}\n"),
                "code.function_declaration",
                "wide",
            ),
            (
                "bound before its bytes",
                format!("export const Big = () => {{\n{body}}};\n"),
                "code.arrow_function",
                "Big",
            ),
        ];
        for (case, src, kind, name) in rows {
            let parsed = crate::parser::FileParser::new()
                .parse_bytes(Utf8Path::new("big.ts"), src.as_bytes())
                .expect("parse");
            let artifact = ArtifactRef::new("github.com/me/split-names", "main").unwrap();
            let mut built = crate::builder::CodeBuilder::new()
                .build_file(
                    &artifact,
                    Snapshot::committed(1).expect("snapshot"),
                    &parsed,
                )
                .expect("build");
            let names: HashMap<NodeId, u64> = built.name_starts.iter().cloned().collect();
            let size = crate::split::SplitSize::declared(
                std::num::NonZeroUsize::new(40).expect("positive"),
            );
            let report = crate::split::split_oversized_content(
                &mut built.nodes,
                &mut built.edges,
                size,
                &|node| node.core.kind.as_str() == kind,
            )
            .expect("split");
            let [unit] = &report.units[..] else {
                panic!("{case}: one unit splits, got {:?}", report.units);
            };
            assert!(unit.pieces.len() > 1, "{case}: several pieces");
            assert_eq!(
                piece_names(&names, &report.units, &built.nodes),
                vec![(unit.pieces[0].clone(), src.find(name).expect("name") as u64)],
                "{case}"
            );
        }
    }
}
