//! Authoritative clocks belong to full ingests, not GDD mapping rows.

use hylla_model::{
    IngestCount, IngestPosition, ReleaseAxisScheme, ReleasePosition, TemporalError, Version,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum IngestGit {
    Gitless,
    Tip { hash: String, ordinal: i64 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestProvenance {
    pub request: IngestPositionRequest,
    pub position: IngestPosition,
    pub last_actual_release: Option<i64>,
    pub git: IngestGit,
}

/// Durable checkpoint payload; absent ownership denotes a legacy checkpoint.
#[derive(Serialize, Deserialize)]
pub struct IngestCheckpointPayload {
    #[serde(flatten)]
    pub provenance: IngestProvenance,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_date_ownership"
    )]
    pub date_ownership: Option<IngestDateOwnership>,
}

fn deserialize_date_ownership<'de, D>(
    deserializer: D,
) -> Result<Option<IngestDateOwnership>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    IngestDateOwnership::deserialize(deserializer).map(Some)
}

/// Scope-bound evidence for candidate-created date cleanup.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IngestDateOwnership {
    pub version: u32,
    pub artifact: hylla_model::ArtifactRef,
    pub candidate: i64,
    pub dates: Vec<IngestOwnedDate>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IngestOwnedDate {
    pub namespace: IngestDateNamespace,
    pub snapshot: i64,
    pub outcome: IngestDateOutcome,
}

/// Date-table identity is part of cleanup ownership, even for equal keys.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IngestDateNamespace {
    Edit,
    Ingest,
}

/// Absence of cleanup evidence is valid only when creation did not occur.
#[derive(Clone, Serialize)]
#[serde(tag = "state")]
pub enum IngestDateOutcome {
    Preexisting,
    NotCreated,
    Created { created: IngestDateIdentity },
}

impl<'de> Deserialize<'de> for IngestDateOutcome {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        // Empty struct variants reject evidence fields that unit variants ignore.
        #[derive(Deserialize)]
        #[serde(tag = "state", deny_unknown_fields)]
        enum Outcome {
            Preexisting {},
            NotCreated {},
            Created { created: IngestDateIdentity },
        }

        Ok(match Outcome::deserialize(deserializer)? {
            Outcome::Preexisting {} => Self::Preexisting,
            Outcome::NotCreated {} => Self::NotCreated,
            Outcome::Created { created } => Self::Created { created },
        })
    }
}

/// Exact metadata prevents cleanup from deleting a replacement row.
#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IngestDateIdentity {
    pub uuid: String,
    pub created_at: String,
    pub backfilled: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IngestPositionRequest {
    pub scheme: ReleaseAxisScheme,
    /// A declared release is not the previous draft position.
    pub release: Option<i64>,
    pub git: IngestGit,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IngestProducerState {
    FreshScope,
    Published(IngestProvenance),
}

#[derive(Debug, thiserror::Error)]
pub enum IngestPositionError {
    #[error("required ingest provenance is missing: {0}")]
    MissingRequired(&'static str),
    #[error(
        "committed-head provenance is missing for {artifact:?} at {head:?}; the next full ingest or commit must record provenance before GDD new-node writes"
    )]
    MissingCommittedHead {
        artifact: hylla_model::ArtifactRef,
        head: hylla_model::Snapshot,
    },
    #[error("committed-head provenance conflicts for {artifact:?} at {head:?}")]
    CommittedHeadConflict {
        artifact: hylla_model::ArtifactRef,
        head: hylla_model::Snapshot,
    },
    #[error("expected a committed legacy head, got {head:?}")]
    InvalidCommittedHead { head: hylla_model::Snapshot },
    #[error("ingest release scheme changed")]
    SchemeMismatch,
    #[error("git availability changed")]
    GitAvailabilityChanged,
    #[error("candidate provenance differs from the authoritative next position")]
    CandidateConflict,
    #[error(transparent)]
    Temporal(#[from] TemporalError),
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_outcome_requires_unambiguous_creation_evidence() {
        for raw in [
            r#"{"state":"Preexisting"}"#,
            r#"{"state":"NotCreated"}"#,
            r#"{"state":"Created","created":{"uuid":"date","created_at":"2001-02-03T04:05:06.007Z","backfilled":false}}"#,
        ] {
            assert!(
                serde_json::from_str::<IngestDateOutcome>(raw).is_ok(),
                "{raw}"
            );
        }
        for raw in [
            r#"{}"#,
            r#"null"#,
            r#"{"state":"Created"}"#,
            r#"{"state":"Created","created":null}"#,
            r#"{"state":"Created","created":{}}"#,
            r#"{"state":"Created","created":false}"#,
            r#"{"state":"NotCreated","created":null}"#,
            r#"{"state":"Preexisting","created":null}"#,
            r#"{"state":"NotCreated","state":"Created"}"#,
            r#"{"state":"Created","created":null,"created":{"uuid":"date","created_at":"2001-02-03T04:05:06.007Z","backfilled":false}}"#,
            r#"{"state":"Created","created":{"uuid":"a","uuid":"b","created_at":"2001-02-03T04:05:06.007Z","backfilled":false}}"#,
        ] {
            assert!(
                serde_json::from_str::<IngestDateOutcome>(raw).is_err(),
                "{raw}"
            );
        }
        for raw in [
            r#"{"snapshot":2}"#,
            r#"{"snapshot":2,"outcome":null}"#,
            r#"{"snapshot":2,"outcome":{"state":"NotCreated"},"outcome":{"state":"Preexisting"}}"#,
            r#"{"snapshot":2,"preexisting":false,"created":null}"#,
        ] {
            assert!(
                serde_json::from_str::<IngestOwnedDate>(raw).is_err(),
                "{raw}"
            );
        }
    }

    fn code(release: Option<i64>) -> IngestPositionRequest {
        IngestPositionRequest {
            scheme: ReleaseAxisScheme::SemverBitpack,
            release,
            git: IngestGit::Gitless,
        }
    }

    #[test]
    fn code_drafts_reuse_last_actual_release_not_the_previous_draft() {
        let first = IngestProducerState::FreshScope
            .resolve(&code(None))
            .unwrap();
        assert_eq!(first.position.release.value, 0);
        assert_eq!(first.last_actual_release, None);
        let released = IngestProducerState::Published(first)
            .resolve(&code(Some(100)))
            .unwrap();
        assert_eq!(released.last_actual_release, Some(100));
        let first_draft = IngestProducerState::Published(released)
            .resolve(&code(None))
            .unwrap();
        let second_draft = IngestProducerState::Published(first_draft)
            .resolve(&code(Some(100)))
            .unwrap();
        assert_eq!(second_draft.position.release.value, 101);
        assert_eq!(second_draft.last_actual_release, Some(100));
        assert_eq!(second_draft.position.snapshot.value(), 4);
        assert!(matches!(
            IngestProducerState::Published(second_draft).resolve(&code(Some(99))),
            Err(IngestPositionError::Temporal(
                TemporalError::Backward { .. }
            ))
        ));
    }

    #[test]
    fn edits_keep_the_full_ingest_count_and_require_published_provenance() {
        let request = code(None);
        assert!(matches!(
            IngestProducerState::FreshScope.resolve_edit(&request),
            Err(IngestPositionError::MissingRequired(_))
        ));
        let first = IngestProducerState::FreshScope.resolve(&request).unwrap();
        let state = IngestProducerState::Published(first.clone());
        let edit = state.resolve_edit(&request).unwrap();
        assert_eq!(edit.position.snapshot, first.position.snapshot);
        // Resolving an edit does not publish or consume the allocator's next count.
        assert_eq!(
            state.resolve(&request).unwrap().position.snapshot.value(),
            2
        );
        let after_edit = IngestProducerState::Published(edit)
            .resolve(&request)
            .unwrap();
        assert_eq!(after_edit.position.snapshot.value(), 2);
    }

    #[test]
    fn edit_resolution_does_not_require_an_available_next_ingest_count() {
        let request = code(None);
        let mut prior = IngestProducerState::FreshScope.resolve(&request).unwrap();
        prior.position.snapshot = IngestCount::try_from(hylla_model::OPEN_END - 1).unwrap();
        let state = IngestProducerState::Published(prior.clone());
        assert_eq!(
            state.resolve_edit(&request).unwrap().position.snapshot,
            prior.position.snapshot
        );
        assert!(matches!(
            state.resolve(&request),
            Err(IngestPositionError::Temporal(TemporalError::Exhausted {
                axis: hylla_model::TemporalAxis::Snapshot
            }))
        ));
    }

    #[test]
    fn git_backward_and_ingest_overflow_are_typed() {
        let mut request = code(None);
        request.git = IngestGit::Tip {
            hash: "tip-a".into(),
            ordinal: 4,
        };
        let mut prior = IngestProducerState::FreshScope.resolve(&request).unwrap();
        request.git = IngestGit::Tip {
            hash: "tip-b".into(),
            ordinal: 3,
        };
        assert!(matches!(
            IngestProducerState::Published(prior.clone()).resolve(&request),
            Err(IngestPositionError::Temporal(TemporalError::Backward {
                axis: hylla_model::TemporalAxis::Git,
                ..
            }))
        ));
        request.git = prior.git.clone();
        prior.position.snapshot = IngestCount::try_from(hylla_model::OPEN_END - 1).unwrap();
        assert!(matches!(
            IngestProducerState::Published(prior).resolve(&request),
            Err(IngestPositionError::Temporal(TemporalError::Exhausted {
                axis: hylla_model::TemporalAxis::Snapshot
            }))
        ));
    }

    #[test]
    fn noncode_counts_drafts_before_and_after_the_first_release() {
        let mut request = IngestPositionRequest {
            scheme: ReleaseAxisScheme::ReleaseDraft,
            release: None,
            git: IngestGit::Gitless,
        };
        let initial = IngestProducerState::FreshScope.resolve(&request).unwrap();
        assert_eq!(initial.position.release.value, 1);
        assert!(initial.position.release.draft);
        assert_eq!(initial.last_actual_release, None);
        let next = IngestProducerState::Published(initial)
            .resolve(&request)
            .unwrap();
        assert_eq!(next.position.release.value, 2);
        assert_eq!(next.last_actual_release, None);
        request.release = Some(3);
        let first = IngestProducerState::Published(next)
            .resolve(&request)
            .unwrap();
        assert_eq!(first.position.release.value, 3 << 42);
        let second = IngestProducerState::Published(first)
            .resolve(&request)
            .unwrap();
        assert_eq!(second.position.release.value, (3 << 42) | 1);
        request.release = None;
        let third = IngestProducerState::Published(second)
            .resolve(&request)
            .unwrap();
        assert_eq!(third.position.release.value, (3 << 42) | 2);
        assert_eq!(third.last_actual_release, Some(3 << 42));
        assert!(matches!(
            IngestProducerState::Published(third).resolve(&code(None)),
            Err(IngestPositionError::SchemeMismatch)
        ));
    }
}

impl IngestProvenance {
    pub fn scope_axes(&self, artifact: hylla_model::ArtifactRef) -> hylla_model::ScopeAxes {
        hylla_model::ScopeAxes {
            scope: hylla_model::Scope::Artifact(artifact),
            scheme: self.position.release.scheme,
            has_git: self.position.git.is_some(),
        }
    }
}

impl IngestProducerState {
    /// Non-ingest corpus edits retain the authoritative full-ingest count.
    /// Release and git coordinates still come from an explicit declaration.
    pub fn resolve_edit(
        &self,
        request: &IngestPositionRequest,
    ) -> Result<IngestProvenance, IngestPositionError> {
        let Self::Published(prior) = self else {
            return Err(IngestPositionError::MissingRequired(
                "published full-ingest provenance",
            ));
        };
        self.resolve_with_count(request, prior.position.snapshot)
    }

    pub fn resolve(
        &self,
        request: &IngestPositionRequest,
    ) -> Result<IngestProvenance, IngestPositionError> {
        let snapshot = match self {
            Self::FreshScope => IngestCount::try_from(1)?,
            Self::Published(prior) => prior.position.snapshot.next()?,
        };
        self.resolve_with_count(request, snapshot)
    }

    fn resolve_with_count(
        &self,
        request: &IngestPositionRequest,
        snapshot: IngestCount,
    ) -> Result<IngestProvenance, IngestPositionError> {
        let prior = match self {
            Self::FreshScope => None,
            Self::Published(prior) => Some(prior),
        };
        if prior.is_some_and(|prior| prior.position.release.scheme != request.scheme) {
            return Err(IngestPositionError::SchemeMismatch);
        }
        let git = match &request.git {
            IngestGit::Gitless => None,
            IngestGit::Tip { hash, ordinal } => {
                if hash.is_empty() {
                    return Err(IngestPositionError::MissingRequired("git tip hash"));
                }
                Some(*ordinal)
            }
        };
        if let Some(prior) = prior {
            if prior.position.git.is_some() != git.is_some() {
                return Err(IngestPositionError::GitAvailabilityChanged);
            }
            if let (Some(old), Some(next)) = (prior.position.git, git) {
                if next < old {
                    return Err(TemporalError::Backward {
                        axis: hylla_model::TemporalAxis::Git,
                        prior: old,
                        next,
                    }
                    .into());
                }
                if next == old && prior.git != request.git {
                    return Err(IngestPositionError::CandidateConflict);
                }
            }
        }
        let last_actual_release = prior.and_then(|prior| prior.last_actual_release);
        let release = match request.scheme {
            ReleaseAxisScheme::SemverBitpack => ReleasePosition::code(
                last_actual_release.map(Version::from_raw),
                request.release.map(Version::from_raw),
            )?,
            ReleaseAxisScheme::ReleaseDraft => match request.release {
                Some(release) => {
                    let release =
                        u32::try_from(release).map_err(|_| TemporalError::InvalidReleaseDraft)?;
                    let declared = ReleasePosition::release_draft(release, 0)?;
                    match prior {
                        Some(prior)
                            if declared.value < prior.position.release.value
                                && prior.last_actual_release != Some(declared.value) =>
                        {
                            return Err(TemporalError::Backward {
                                axis: hylla_model::TemporalAxis::Version,
                                prior: prior.position.release.value,
                                next: declared.value,
                            }
                            .into());
                        }
                        Some(prior) if prior.last_actual_release == Some(declared.value) => {
                            prior.position.release.next_release_draft()?
                        }
                        _ => declared,
                    }
                }
                None => match prior {
                    Some(prior) => prior.position.release.next_release_draft()?,
                    None => ReleasePosition::release_draft(0, 1)?,
                },
            },
        };
        if let Some(prior) = prior
            && release.value < prior.position.release.value
        {
            return Err(TemporalError::Backward {
                axis: hylla_model::TemporalAxis::Version,
                prior: prior.position.release.value,
                next: release.value,
            }
            .into());
        }
        let position = IngestPosition {
            release,
            git,
            snapshot,
        };
        position.validate()?;
        Ok(IngestProvenance {
            request: request.clone(),
            position,
            last_actual_release: if release.draft {
                last_actual_release
            } else {
                Some(release.value)
            },
            git: request.git.clone(),
        })
    }
}
