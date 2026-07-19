//! `StorageError` — the one typed error enum every `Storage`/`BlobStore`
//! adapter returns.
//!
//! The Go MVP's storage adapter leaned on substring-matching driver error
//! text to distinguish "not found" from "backend broke" (see
//! `RUST_REWRITE_EVALUATION.md` storage-model DROP item: "string-substring
//! error detection"). Every adapter-observable outcome this crate's callers
//! need to branch on gets its own variant here instead: a missing artifact is
//! never a zero-value `ArtifactMeta`, it is `StorageError::ArtifactNotFound`.
//! Adapter-internal failures that callers cannot meaningfully branch on
//! (a libsql I/O error, an FTS index failure) are wrapped opaquely in
//! [`StorageError::Backend`] rather than each adapter inventing its own
//! error type that this crate would then have to know about.

use hylla_model::{ArtifactRef, NodeId, Scope};
use thiserror::Error;

/// Errors returned by any [`crate::traits::Storage`] or
/// [`crate::blob::BlobStore`] implementation.
///
/// Callers branch on the variant (never on `Display` text) — e.g.
/// `Storage::get_artifact` returning `Err(StorageError::ArtifactNotFound(_))`
/// is how "no such artifact" is distinguished from every other failure mode,
/// replacing the Go MVP's ambiguous zero-value-vs-error return shape.
#[derive(Debug, Error)]
pub enum StorageError {
    /// `get_artifact`/`delete_artifact` was asked for a key with no row —
    /// never a silently-returned zero-value `ArtifactMeta`.
    #[error("artifact not found: {0}")]
    ArtifactNotFound(ArtifactRef),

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

    /// `apply_cas` found the target node's open row no longer matches its
    /// [`crate::CasExpectation`] (SPEC §6.7.6.2): it was concurrently mutated,
    /// evicted, or returned to a prior content value (ABA, caught by
    /// `version_start`) between the GDD file-edit resolve and the graph-leg
    /// write. A LOUD failure with zero writes — never a silent no-op that
    /// would leave the landed file edit orphaned from its graph projection.
    #[error("CAS drift on node {id}: {detail}")]
    CasDrift {
        /// The node whose open row failed the compare-and-set.
        id: NodeId,
        /// Which field drifted (version_start / region_hash / no open row),
        /// for diagnostics — callers branch on the VARIANT, never this text.
        detail: String,
    },

    /// A plain [`Storage::apply`] batch (the GENERAL write unit) carried TWO+
    /// rows for ONE node/edge identity (DL-63 ruling 1). The adapter's ordered
    /// `ON CONFLICT (… version_start) DO UPDATE` upsert would resolve them as a
    /// silent in-place clobber, whose OUTCOME depends on batch order — a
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
    /// `(artifact_id, branch, snapshot)` key that already has a row (SPEC
    /// §3.1.2.2, F4 ruling). The snapshot↔version mapping is WRITE-ONCE: a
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

    /// `snapshot_versions` carried a row with a NON-NULL `version` but a NULL
    /// `scheme` (DL-25 F8): a STALE row written before the scheme discriminator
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
    /// hold (F5 substrate, DL-5): the open row the GDD working-band edit
    /// targeted drifted its working snapshot or its `region_hash`, or was
    /// evicted / duplicated / lost its locator between the caller's read and
    /// the advance. A LOUD, zero-write reject carrying a typed
    /// [`WorkingAdvanceConflict`] discriminant — callers branch on the
    /// discriminant, NEVER on `Display` text — never the silent 0-row no-op an
    /// in-place `UPDATE ... WHERE version_start = ?` would otherwise become.
    #[error("working-advance conflict on node {id}: {conflict}")]
    WorkingAdvance {
        /// The node whose open row failed the compare-and-set.
        id: NodeId,
        /// Which invariant the open row violated (typed, branchable).
        conflict: WorkingAdvanceConflict,
    },

    /// [`crate::traits::Storage::advance_working`]/[`advance_working_set`]'s
    /// DEFAULT reject: an adapter that does not back the GDD working band (any
    /// storage double that is not the embedded libsql adapter) inherits a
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
    /// side-store (SPEC §14.4, the DOI-keyed evidence `veracity` grounds on)
    /// inherits a fail-loud "unsupported" rather than a silent success (write
    /// legs) or a silent empty `Vec` (read legs — which would falsely assert "no
    /// evidence/binding exists"). The embedded libsql adapter OVERRIDES all four
    /// methods with the real side-store and never returns this. Mirrors the
    /// [`StorageError::WorkingAdvanceUnsupported`] precedent.
    #[error("external-fact side-store is not supported by this storage adapter")]
    ExternalFactsUnsupported,

    /// [`crate::traits::Storage::record_activation`] / `activations`'s DEFAULT
    /// reject: an adapter that does not back the NON-VERSIONED activation
    /// side-table (SPEC §14.4 layer 3, §1.1.27 — the usage signal owned by
    /// `hylla-search`, never carried through `apply()`) inherits a fail-loud
    /// "unsupported" rather than a silent success (write leg) or a silent
    /// empty map (read leg, which would falsely assert "no node was ever
    /// used"). The embedded libsql adapter OVERRIDES both methods and never
    /// returns this. Mirrors the [`StorageError::ExternalFactsUnsupported`]
    /// precedent.
    #[error("activation side-table is not supported by this storage adapter")]
    ActivationUnsupported,

    /// [`crate::traits::Storage::apply_cas`] under
    /// [`crate::CasIntent::VeracityWrite`] (or a plain [`crate::traits::Storage::apply`])
    /// was handed a batch minting a node/edge at a GDD *working-band* snapshot
    /// (`>= SCALE`, off a committed `SCALE` boundary). A veracity write / general
    /// apply targets COMMITTED content, so a working-band row is exactly the
    /// residue the next ingest's `reconcile_working_band` would silently DESTROY
    /// (DL-43 MAJOR-2) — rejected LOUD with zero writes. Distinct from
    /// [`StorageError::WorkingAdvance`], the LEGITIMATE GDD edit primitive: this
    /// is the general/veracity path refusing working-band residue it must never
    /// create. Callers branch on the VARIANT, never `Display` text.
    #[error(
        "apply rejected: version_start {version_start} is a GDD working band (>= SCALE, off a committed boundary) — working-band writes go through advance_working/promote_working"
    )]
    WorkingBandApply {
        /// The offending packed `version_start`.
        version_start: i64,
    },

    /// [`crate::traits::Storage::advance_artifact_latest_version`] was handed a
    /// candidate that lands in a GDD *working band* (`>= SCALE`, off a committed
    /// `SCALE` boundary). A head advance records COMMITTED band identity only, so
    /// a working-band candidate is a caller bug — the residue the next ingest's
    /// `reconcile_working_band` would sweep. Rejected LOUD on EVERY adapter (the
    /// libsql adapter's single-statement upsert AND the in-process port double)
    /// with ZERO writes, so the two backends can never diverge on it (F-D1 M1:
    /// libsql's old raw-`MAX` upsert would have ADVANCED the head to the
    /// working-band value while a band-compare no-oped). Callers branch on the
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
    /// race; the embedded libsql adapter, the in-process port double, and the
    /// forwarding wrappers all OVERRIDE it. Mirrors the
    /// [`StorageError::WorkingAdvanceUnsupported`]/[`ExternalFactsUnsupported`]
    /// fail-loud-default precedent.
    #[error("atomic advance_artifact_latest_version is not supported by this storage adapter")]
    ArtifactAdvanceUnsupported,

    /// An adapter-internal failure (transport, driver, serialization) that
    /// callers cannot branch on by variant — wrapped opaquely so this crate
    /// never needs to depend on `libsql`/driver crates to express it.
    #[error("storage backend error: {0}")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync + 'static>),
}

/// The typed discriminant of a [`StorageError::WorkingAdvance`] — the specific
/// invariant the open row violated when [`crate::traits::Storage::advance_working`]
/// ran its compare-and-set (SPEC §6.7.6.1/§6.7.6.2, DL-5). Kept a separate,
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
    /// caller resolved against — a concurrent edit changed this node's content
    /// (§6.7.6.1).
    #[error("region_hash drift: open row anchors {actual}, caller expected {expected}")]
    RegionHash {
        /// The `region_hash` the caller's expectation carried.
        expected: String,
        /// The `region_hash` the open row's locator actually anchors.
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
    /// The open row carries no locator, so there is no `region_hash` to anchor
    /// the content CAS against.
    #[error("open row has no locator to anchor a region_hash compare-and-set against")]
    NoLocator,
    /// One [`crate::traits::Storage::advance_working_set`] batch named the same
    /// node identity twice — a double-advance in ONE atomic fold is ambiguous
    /// (which edit wins, at what seq), so it is a typed zero-write reject
    /// rather than silently applying one and dropping the other.
    #[error("node identity appears more than once in one advance_working_set batch")]
    DuplicateNode,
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

    #[test]
    fn validation_error_converts_via_from() {
        let node_err = hylla_model::NodeError::EmptyName;
        let cs_err = hylla_model::ChangeSetError::Node(node_err);
        let err: StorageError = cs_err.into();
        assert!(matches!(err, StorageError::Validation(_)));
    }
}
