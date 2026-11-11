//! Entry-point provenance stays independent of the legacy edit clock.

use camino::Utf8Path;
use hylla_model::{ArtifactRef, IngestPosition, ReleaseAxisScheme, Snapshot, Version};
use hylla_storage::{IngestGit, IngestPositionRequest, Storage, StorageError};
use serde::{Deserialize, Serialize};

/// The caller declares how its release input is encoded.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReleaseSchemeInput {
    SemverBitpack,
    ReleaseDraft,
}

impl std::str::FromStr for ReleaseSchemeInput {
    type Err = PositionInputError;

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        match value {
            "semver_bitpack" => Ok(Self::SemverBitpack),
            "release_draft" => Ok(Self::ReleaseDraft),
            _ => Err(PositionInputError::Scheme),
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum PositionInputError {
    #[error("release_scheme is required: semver_bitpack or release_draft")]
    Scheme,
    #[error("release_draft requires a canonical unsigned release number")]
    ReleaseNumber,
    #[error(transparent)]
    Semver(#[from] hylla_model::release::SemverParseError),
    #[error(transparent)]
    Git(#[from] crate::GitError),
}

impl From<PositionInputError> for StorageError {
    fn from(error: PositionInputError) -> Self {
        Self::Backend(Box::new(error))
    }
}

pub fn position_request(
    repo: &Utf8Path,
    scheme: Option<ReleaseSchemeInput>,
    release: Option<&str>,
) -> Result<IngestPositionRequest, PositionInputError> {
    let scheme = scheme.ok_or(PositionInputError::Scheme)?;
    let (scheme, release) = match scheme {
        ReleaseSchemeInput::SemverBitpack => (
            ReleaseAxisScheme::SemverBitpack,
            release
                .map(Version::parse_semver)
                .transpose()?
                .map(Version::value),
        ),
        ReleaseSchemeInput::ReleaseDraft => (
            ReleaseAxisScheme::ReleaseDraft,
            release
                .map(|raw| -> Result<i64, PositionInputError> {
                    let value = raw
                        .parse::<u32>()
                        .map_err(|_| PositionInputError::ReleaseNumber)?;
                    if value.to_string() != raw {
                        return Err(PositionInputError::ReleaseNumber);
                    }
                    Ok(i64::from(value))
                })
                .transpose()?,
        ),
    };
    let git = match crate::head_provenance(repo) {
        Ok(provenance) => IngestGit::Tip {
            hash: provenance.hash,
            ordinal: provenance.ordinal,
        },
        Err(crate::GitError::NotAGitRepo { .. }) => IngestGit::Gitless,
        Err(error) => return Err(error.into()),
    };
    Ok(IngestPositionRequest {
        scheme,
        release,
        git,
    })
}

/// Only an unfinished candidate is recovery. A completed equal release is a new draft.
pub async fn resolve_position(
    storage: &dyn Storage,
    artifact: &ArtifactRef,
    request: &IngestPositionRequest,
) -> Result<(Snapshot, IngestPosition), StorageError> {
    if let Some(checkpoint) = storage.ingest_checkpoint(artifact).await?
        && checkpoint.state == hylla_storage::IngestCheckpointState::Applied
    {
        if checkpoint.provenance.request != *request {
            return Err(StorageError::IngestPosition(
                hylla_storage::IngestPositionError::CandidateConflict,
            ));
        }
        return Ok((
            checkpoint.candidate_snapshot,
            checkpoint.provenance.position,
        ));
    }
    let provenance = storage
        .ingest_producer_state(artifact)
        .await?
        .resolve(request)
        .map_err(StorageError::IngestPosition)?;
    let snapshot = match storage.get_artifact(artifact).await {
        Ok(meta) => {
            let band = meta.latest_version.band();
            Snapshot::committed(band.checked_add(1).ok_or_else(|| {
                StorageError::Backend(Box::new(hylla_model::ModelError::SnapshotBandOverflow {
                    band,
                }))
            })?)
            .map_err(|error| StorageError::Backend(Box::new(error)))?
        }
        Err(StorageError::ArtifactNotFound(_)) => {
            Snapshot::committed(1).map_err(|error| StorageError::Backend(Box::new(error)))?
        }
        Err(error) => return Err(error),
    };
    Ok((snapshot, provenance.position))
}

/// Non-ingest writes use the last published clocks without advancing the ingest count.
pub(crate) async fn published_position<S: Storage + ?Sized>(
    storage: &S,
    scope: &hylla_model::Scope,
) -> Result<IngestPosition, StorageError> {
    let hylla_model::Scope::Artifact(artifact) = scope else {
        return Err(StorageError::IngestPosition(
            hylla_storage::IngestPositionError::MissingRequired(
                "artifact-scoped operation position",
            ),
        ));
    };
    match storage.ingest_producer_state(artifact).await? {
        hylla_storage::IngestProducerState::Published(provenance) => Ok(provenance.position),
        hylla_storage::IngestProducerState::FreshScope => Err(StorageError::IngestPosition(
            hylla_storage::IngestPositionError::MissingRequired("published operation position"),
        )),
    }
}

/// The compatibility mapping does not supply any of the authoritative clocks.
pub async fn publication_mapping(
    storage: &dyn Storage,
    artifact: &ArtifactRef,
    snapshot: Snapshot,
    request: &IngestPositionRequest,
    label: Option<String>,
) -> Result<Option<hylla_storage::SnapshotVersion>, StorageError> {
    if let Some(checkpoint) = storage.ingest_checkpoint(artifact).await?
        && checkpoint.state == hylla_storage::IngestCheckpointState::Applied
        && checkpoint.candidate_snapshot == snapshot
    {
        return Ok(checkpoint.publication_mapping);
    }
    // The legacy table cannot encode non-code releases or repeat a git hash.
    // Full-ingest provenance retains both without inventing a legacy stamp.
    if request.scheme == ReleaseAxisScheme::ReleaseDraft {
        return Ok(None);
    }
    if let IngestGit::Tip { hash, .. } = &request.git
        && storage
            .snapshot_versions(artifact)
            .await?
            .iter()
            .any(|mapping| mapping.git_hash.as_ref() == Some(hash))
    {
        return Ok(None);
    }
    Ok(Some(hylla_storage::SnapshotVersion {
        snapshot,
        version: match (request.scheme, request.release, &request.git) {
            (ReleaseAxisScheme::SemverBitpack, Some(value), _) => {
                Some(hylla_model::ReleaseStamp::semver_bitpack(value))
            }
            (_, None, IngestGit::Tip { ordinal, .. }) => {
                Some(hylla_model::ReleaseStamp::git_ordinal(*ordinal))
            }
            _ => None,
        },
        label,
        git_hash: match &request.git {
            IngestGit::Gitless => None,
            IngestGit::Tip { hash, .. } => Some(hash.clone()),
        },
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_scheme_and_malformed_release_refuse_before_git_reads() {
        let root = Utf8Path::new("/not-an-ingest-fixture");
        assert!(matches!(
            position_request(root, None, Some("1.2.3")),
            Err(PositionInputError::Scheme)
        ));
        assert!(matches!(
            position_request(root, Some(ReleaseSchemeInput::ReleaseDraft), Some("01")),
            Err(PositionInputError::ReleaseNumber)
        ));
        assert!(matches!(
            position_request(root, Some(ReleaseSchemeInput::SemverBitpack), Some("")),
            Err(PositionInputError::Semver(_))
        ));
    }

    #[test]
    fn equal_release_is_a_new_draft_with_an_independent_ingest_count() {
        let request = IngestPositionRequest {
            scheme: ReleaseAxisScheme::SemverBitpack,
            release: Some(Version::parse_semver("1.2.3").unwrap().value()),
            git: IngestGit::Tip {
                hash: "fixture-tip".into(),
                ordinal: 7,
            },
        };
        let first = hylla_storage::IngestProducerState::FreshScope
            .resolve(&request)
            .unwrap();
        let next = hylla_storage::IngestProducerState::Published(first.clone())
            .resolve(&request)
            .unwrap();
        assert!(next.position.release.draft);
        assert_eq!(
            next.position.release.value,
            first.position.release.value + 1
        );
        assert_eq!(next.position.git, Some(7));
        assert_eq!(next.position.snapshot.value(), 2);
    }
}
