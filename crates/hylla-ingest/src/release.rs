//! The release side of an ingest: the committed snapshot it takes, and the
//! snapshot↔version mapping it publishes beside the graph head.
//!
//! Every host (the command line, MCP and the front end) takes these from here,
//! so one ingest of one artifact lands on the same band and records the same
//! release whichever host started it.

use camino::Utf8Path;
use hylla_model::{ArtifactRef, ModelError, ReleaseStamp, Snapshot};
use hylla_storage::{SnapshotVersion, Storage, StorageError};

use crate::git::{CommitProvenance, GitError, head_provenance};

/// Why [`next_committed_snapshot`] could not name a snapshot. Each host maps
/// it into its own error type.
#[derive(Debug, thiserror::Error)]
pub enum NextSnapshotError {
    /// Reading the artifact's latest committed band failed.
    #[error(transparent)]
    Storage(StorageError),
    /// The next band does not fit a snapshot.
    #[error(transparent)]
    Snapshot(ModelError),
}

/// Next COMMITTED ingest snapshot for `artifact`: band `N+1` where `N` is the
/// artifact's currently-recorded max committed band, or band `1` for a first
/// ingest (no artifact row yet). Repeat ingests advance by exactly one dense
/// band, so no ingest writes a raw sub-`SCALE` band-0 snapshot that a GDD edit
/// or a reconcile sweep would treat as working-band residue. Fail-loud on any
/// storage read error or band overflow; never a coerced snapshot. The result is
/// strictly forward of `latest_version`, so the pipeline's own forward-only
/// guard always admits it.
///
/// # Errors
/// [`NextSnapshotError::Storage`] when the artifact read fails for any reason
/// but a missing artifact; [`NextSnapshotError::Snapshot`] when the next band
/// overflows or is negative.
pub async fn next_committed_snapshot<S>(
    storage: &S,
    artifact: &ArtifactRef,
) -> Result<Snapshot, NextSnapshotError>
where
    S: Storage + ?Sized,
{
    let next = match storage.get_artifact(artifact).await {
        Ok(meta) => meta.latest_version.next_committed(),
        Err(StorageError::ArtifactNotFound(_)) => Snapshot::committed(1),
        Err(other) => return Err(NextSnapshotError::Storage(other)),
    };
    next.map_err(NextSnapshotError::Snapshot)
}

/// The snapshot↔version mapping a git-aware ingest of `repo` publishes, or
/// `None` when there is no release identity to claim.
///
/// A non-git root carries no provenance.
///
/// # Errors
/// Any [`GitError`] but [`GitError::NotAGitRepo`], before any write.
pub fn release_mapping(
    snapshot: Snapshot,
    repo: &Utf8Path,
    release_version: Option<i64>,
    release_label: Option<String>,
) -> Result<Option<SnapshotVersion>, GitError> {
    let provenance = match head_provenance(repo) {
        Ok(prov) => Some(prov),
        Err(GitError::NotAGitRepo { .. }) => None,
        Err(other) => return Err(other),
    };
    Ok(build_release_mapping(
        snapshot,
        release_version,
        release_label,
        provenance.as_ref(),
    ))
}

/// Composes the write-once snapshot↔version mapping row (pure, no I/O), or
/// `None` when there is no release identity to claim (a non-git ingest with no
/// `--release-version`/`--release-label`).
///
/// SCHEME-TAGGED `version` ([`ReleaseStamp`]). The recorded release
/// value is one of two scheme-tagged encodings, chosen by precedence:
/// - EXPLICIT `--release-version` ⇒ a `SemverBitpack` stamp of the value the
///   caller has already bit-packed. An explicit release WINS even on a git repo, so the git ordinal is
///   NOT recorded — only `git_hash` rides along as raw provenance.
/// - AUTO-GIT (git provenance present, no explicit release) ⇒ a `GitOrdinal`
///   stamp of the HEAD first-parent `ordinal`. The ordinal is a first-class
///   range-queryable version WITHIN the `GitOrdinal` scheme; the persisted
///   per-row `scheme` discriminator keeps it from ever cross-comparing against
///   a `SemverBitpack` value: the release resolver folds only the rows of the
///   scheme it was asked for, so an ordinal and a semver are never ordered
///   against each other, and the ordinal need not be dropped to avoid that.
/// - NO provenance + no explicit release ⇒ `version: None` (a label-only row, or
///   nothing to claim).
#[must_use]
pub fn build_release_mapping(
    snapshot: Snapshot,
    release_version: Option<i64>,
    release_label: Option<String>,
    provenance: Option<&CommitProvenance>,
) -> Option<SnapshotVersion> {
    let git_hash = provenance.map(|p| p.hash.clone());
    // Precedence and recording. An explicit `--release-version` WINS as
    // a `SemverBitpack` stamp (the git ordinal, if any, is dropped — only its
    // `git_hash` is kept below). With no explicit release, an auto-git ingest
    // stamps the HEAD first-parent `ordinal` as a `GitOrdinal` release value; its
    // scheme tag keeps it range-queryable WITHIN its own scheme, never cross-
    // compared against a `SemverBitpack` value. A non-git ingest (no provenance)
    // with no explicit release has no version to claim.
    let version = match (release_version, provenance) {
        (Some(packed), _) => Some(ReleaseStamp::semver_bitpack(packed)),
        (None, Some(prov)) => Some(ReleaseStamp::git_ordinal(prov.ordinal)),
        (None, None) => None,
    };
    if version.is_none() && release_label.is_none() && git_hash.is_none() {
        return None;
    }
    Some(SnapshotVersion {
        snapshot,
        version,
        label: release_label,
        git_hash,
    })
}

/// The mapping an ingest with an explicit release and nothing else publishes:
/// the release stamp alone, with no label and no git hash.
#[must_use]
pub fn exact_release_mapping(snapshot: Snapshot, release: ReleaseStamp) -> SnapshotVersion {
    SnapshotVersion {
        snapshot,
        version: Some(release),
        label: None,
        git_hash: None,
    }
}

/// True when `mapping` is exactly what [`exact_release_mapping`] builds for
/// `release`, whatever its snapshot.
#[must_use]
pub fn release_matches(mapping: &SnapshotVersion, release: ReleaseStamp) -> bool {
    mapping.version == Some(release) && mapping.label.is_none() && mapping.git_hash.is_none()
}
