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

    /// An adapter-internal failure (transport, driver, serialization) that
    /// callers cannot branch on by variant — wrapped opaquely so this crate
    /// never needs to depend on `libsql`/driver crates to express it.
    #[error("storage backend error: {0}")]
    Backend(#[source] Box<dyn std::error::Error + Send + Sync + 'static>),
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
