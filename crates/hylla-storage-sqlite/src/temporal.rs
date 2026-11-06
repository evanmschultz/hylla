//! Independent bounds on the ordinary graph rows.

use hylla_model::{AxisWindows, WindowEndpoints};
use rusqlite::{Connection, Row};

use crate::{SqliteError, SqliteStorage};
use hylla_model::ArtifactRef;
use hylla_storage::{IngestPositionError, IngestProducerState, IngestProvenance};
use rusqlite::OptionalExtension;

pub(crate) fn producer_state(
    conn: &Connection,
    artifact: &ArtifactRef,
) -> Result<IngestProducerState, SqliteError> {
    let raw: Option<String> = conn
        .query_row(
            "SELECT provenance FROM ingest_producer_state WHERE artifact_id=?1 AND branch=?2",
            (artifact.artifact_id.as_str(), artifact.branch.as_str()),
            |row| row.get(0),
        )
        .optional()?;
    match raw {
        Some(raw) => {
            let provenance = decode_provenance(&raw)?;
            let stored = conn.query_row("SELECT release_scheme,last_actual_release,release_position,release_draft,ingest_count,git_hash,git_ordinal FROM ingest_producer_state WHERE artifact_id=?1 AND branch=?2",
                (artifact.artifact_id.as_str(), artifact.branch.as_str()), |row| Ok((row.get::<_, String>(0)?,row.get::<_, Option<i64>>(1)?,row.get::<_, i64>(2)?,row.get::<_, bool>(3)?,row.get::<_, i64>(4)?,row.get::<_, Option<String>>(5)?,row.get::<_, Option<i64>>(6)?)))?;
            let scheme = match provenance.position.release.scheme {
                hylla_model::ReleaseAxisScheme::SemverBitpack => "semver_bitpack",
                hylla_model::ReleaseAxisScheme::ReleaseDraft => "release_draft",
            };
            let hash = match &provenance.git {
                hylla_storage::IngestGit::Gitless => None,
                hylla_storage::IngestGit::Tip { hash, .. } => Some(hash.clone()),
            };
            if stored
                != (
                    scheme.to_owned(),
                    provenance.last_actual_release,
                    provenance.position.release.value,
                    provenance.position.release.draft,
                    provenance.position.snapshot.value(),
                    hash,
                    provenance.position.git,
                )
            {
                return Err(IngestPositionError::CandidateConflict.into());
            }
            Ok(IngestProducerState::Published(provenance))
        }
        None => {
            let has_head: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM artifacts WHERE artifact_id=?1 AND branch=?2)",
                (artifact.artifact_id.as_str(), artifact.branch.as_str()),
                |row| row.get(0),
            )?;
            if has_head {
                return Err(IngestPositionError::MissingRequired(
                    "published full-ingest provenance",
                )
                .into());
            }
            Ok(IngestProducerState::FreshScope)
        }
    }
}

pub(crate) fn decode_provenance(raw: &str) -> Result<IngestProvenance, SqliteError> {
    let provenance: IngestProvenance = serde_json::from_str(raw)
        .map_err(|error| SqliteError::CorruptRow(format!("invalid ingest provenance: {error}")))?;
    provenance.position.validate()?;
    if provenance.request.scheme != provenance.position.release.scheme
        || provenance.request.git != provenance.git
    {
        return Err(IngestPositionError::CandidateConflict.into());
    }
    let ordinal = match &provenance.git {
        hylla_storage::IngestGit::Gitless => None,
        hylla_storage::IngestGit::Tip { hash, ordinal } if !hash.is_empty() => Some(*ordinal),
        _ => return Err(IngestPositionError::MissingRequired("git tip hash").into()),
    };
    if ordinal != provenance.position.git {
        return Err(IngestPositionError::CandidateConflict.into());
    }
    if let Some(release) = provenance.last_actual_release {
        let position = hylla_model::ReleasePosition {
            scheme: provenance.position.release.scheme,
            value: release,
            draft: false,
        };
        position.validate()?;
        if release > provenance.position.release.value {
            return Err(IngestPositionError::CandidateConflict.into());
        }
    }
    let release = provenance.position.release;
    if !release.draft
        && (provenance.last_actual_release != Some(release.value)
            || provenance.request.release.is_none())
    {
        return Err(IngestPositionError::CandidateConflict.into());
    }
    match provenance.request.scheme {
        hylla_model::ReleaseAxisScheme::SemverBitpack => {
            if release.draft
                && hylla_model::ReleasePosition::code(
                    provenance
                        .last_actual_release
                        .map(hylla_model::Version::from_raw),
                    None,
                )? != release
            {
                return Err(IngestPositionError::CandidateConflict.into());
            }
            if let Some(declared) = provenance.request.release
                && provenance.last_actual_release != Some(declared)
            {
                return Err(IngestPositionError::CandidateConflict.into());
            }
        }
        hylla_model::ReleaseAxisScheme::ReleaseDraft => {
            let (actual, _, _) = hylla_model::Version::from_raw(release.value).components();
            let expected = (actual != 0)
                .then_some(i64::from(actual) << (2 * hylla_model::Version::COMPONENT_BITS));
            if provenance.last_actual_release != expected
                || provenance
                    .request
                    .release
                    .is_some_and(|declared| declared != i64::from(actual))
            {
                return Err(IngestPositionError::CandidateConflict.into());
            }
        }
    }
    Ok(provenance)
}

pub(crate) fn publish_provenance(
    conn: &Connection,
    artifact: &ArtifactRef,
    provenance: &IngestProvenance,
) -> Result<(), SqliteError> {
    let raw = serde_json::to_string(provenance)
        .map_err(|error| SqliteError::CorruptRow(format!("invalid ingest provenance: {error}")))?;
    let scheme = match provenance.position.release.scheme {
        hylla_model::ReleaseAxisScheme::SemverBitpack => "semver_bitpack",
        hylla_model::ReleaseAxisScheme::ReleaseDraft => "release_draft",
    };
    let hash = match &provenance.git {
        hylla_storage::IngestGit::Gitless => None,
        hylla_storage::IngestGit::Tip { hash, .. } => Some(hash.as_str()),
    };
    conn.execute("INSERT INTO ingest_producer_state(artifact_id,branch,provenance,release_scheme,last_actual_release,release_position,release_draft,ingest_count,git_hash,git_ordinal)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10)
        ON CONFLICT(artifact_id,branch) DO UPDATE SET provenance=excluded.provenance,
        release_scheme=excluded.release_scheme,last_actual_release=excluded.last_actual_release,
        release_position=excluded.release_position,release_draft=excluded.release_draft,
        ingest_count=excluded.ingest_count,git_hash=excluded.git_hash,git_ordinal=excluded.git_ordinal",
        rusqlite::params![artifact.artifact_id.as_str(), artifact.branch.as_str(), raw, scheme,
            provenance.last_actual_release, provenance.position.release.value, provenance.position.release.draft,
            provenance.position.snapshot.value(), hash, provenance.position.git])?;
    Ok(())
}

impl SqliteStorage {
    pub async fn ingest_producer_state(
        &self,
        artifact: &ArtifactRef,
    ) -> Result<IngestProducerState, SqliteError> {
        let artifact = artifact.clone();
        self.conn
            .with_read(move |conn| producer_state(conn, &artifact))
            .await
    }
}

#[cfg(test)]
mod producer_tests {
    use super::*;
    use hylla_model::{ChangeSet, ReleaseAxisScheme, Scope, Snapshot};
    use hylla_storage::{
        INGEST_RECEIPT_PAYLOAD_VERSION, IngestCandidateApply, IngestDigest, IngestFinalize,
        IngestGit, IngestPositionRequest,
    };

    fn declaration() -> IngestPositionRequest {
        IngestPositionRequest {
            scheme: ReleaseAxisScheme::SemverBitpack,
            release: None,
            git: IngestGit::Gitless,
        }
    }

    async fn store() -> SqliteStorage {
        let store = SqliteStorage::open_in_memory().await.unwrap();
        store.ensure_schema().await.unwrap();
        store
    }

    fn candidate(
        artifact: &ArtifactRef,
        request: IngestPositionRequest,
        position: hylla_model::IngestPosition,
        token: char,
    ) -> IngestCandidateApply {
        IngestCandidateApply {
            position_request: request,
            artifact: artifact.clone(),
            expected_base: None,
            expected_mutation_epoch: 0,
            candidate: Snapshot::committed(1).unwrap(),
            publication_mapping: None,
            request_digest: IngestDigest::new(token.to_string().repeat(64)).unwrap(),
            write_digest: IngestDigest::new("b".repeat(64)).unwrap(),
            changes: ChangeSet {
                scope: Scope::Artifact(artifact.clone()),
                position,
                nodes: vec![],
                edges: vec![],
                evict_file_paths: vec![],
            },
            retained_summary_invalidations: vec![],
            embeddings: vec![],
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            receipt_seed: vec![1],
        }
    }

    fn finalize(request: &IngestCandidateApply) -> IngestFinalize {
        IngestFinalize {
            artifact: request.artifact.clone(),
            candidate: request.candidate,
            publication_mapping: None,
            request_digest: request.request_digest.clone(),
            payload_version: INGEST_RECEIPT_PAYLOAD_VERSION,
            result_receipt: vec![2],
            split_label: None,
            structural_only: true,
        }
    }

    #[tokio::test]
    async fn fresh_reserve_replay_finalize_preserves_exact_full_ingest_count() {
        let store = store().await;
        let artifact = ArtifactRef::new("producer", "main").unwrap();
        let state = store.ingest_producer_state(&artifact).await.unwrap();
        assert_eq!(state, IngestProducerState::FreshScope);
        let provenance = state.resolve(&declaration()).unwrap();
        assert_eq!(provenance.position.snapshot.value(), 1);
        let request = candidate(&artifact, declaration(), provenance.position, 'a');
        let applied = store.apply_ingest_candidate(request.clone()).await.unwrap();
        assert!(applied.newly_applied);
        assert_eq!(applied.checkpoint.provenance, provenance);
        assert_eq!(
            store.ingest_producer_state(&artifact).await.unwrap(),
            IngestProducerState::FreshScope
        );
        assert!(
            !store
                .apply_ingest_candidate(request.clone())
                .await
                .unwrap()
                .newly_applied
        );
        assert!(
            store
                .finalize_ingest_candidate(finalize(&request))
                .await
                .unwrap()
                .newly_finalized
        );
        assert!(
            !store
                .finalize_ingest_candidate(finalize(&request))
                .await
                .unwrap()
                .newly_finalized
        );
        let published = store.ingest_producer_state(&artifact).await.unwrap();
        assert_eq!(published, IngestProducerState::Published(provenance));
        store
            .record_snapshot_version(
                &artifact,
                &hylla_storage::SnapshotVersion {
                    snapshot: Snapshot::committed(2).unwrap(),
                    version: None,
                    label: None,
                    git_hash: None,
                },
            )
            .await
            .unwrap();
        assert_eq!(
            store.ingest_producer_state(&artifact).await.unwrap(),
            published
        );
        assert_eq!(
            published
                .resolve(&declaration())
                .unwrap()
                .position
                .snapshot
                .value(),
            2
        );
    }

    #[tokio::test]
    async fn gdd_publication_retains_the_last_full_ingest_count() {
        let store = store().await;
        let artifact = ArtifactRef::new("edit-count", "main").unwrap();
        let request = declaration();
        let first = IngestProducerState::FreshScope.resolve(&request).unwrap();
        let ingest = candidate(&artifact, request.clone(), first.position, 'a');
        store.apply_ingest_candidate(ingest.clone()).await.unwrap();
        store
            .finalize_ingest_candidate(finalize(&ingest))
            .await
            .unwrap();
        let state = store.ingest_producer_state(&artifact).await.unwrap();
        let edit = state.resolve_edit(&request).unwrap();
        let promote = hylla_storage::PromoteWorking {
            artifact: artifact.clone(),
            band: 1,
            position: edit.position,
            version: None,
            label: None,
            git_hash: None,
        };
        let mut fabricated_count = promote.clone();
        fabricated_count.position.snapshot = first.position.snapshot.next().unwrap();
        assert!(matches!(
            store.promote_working(fabricated_count).await,
            Err(SqliteError::IngestPosition(
                IngestPositionError::CandidateConflict
            ))
        ));
        assert!(store.snapshot_versions(&artifact).await.unwrap().is_empty());
        store.promote_working(promote).await.unwrap();
        assert_eq!(store.ingest_producer_state(&artifact).await.unwrap(), state);
        assert_eq!(
            state.resolve(&request).unwrap().position.snapshot.value(),
            2
        );
    }

    #[tokio::test]
    async fn publication_mapping_matches_authoritative_axes_before_any_write() {
        for declaration in [
            IngestPositionRequest {
                scheme: ReleaseAxisScheme::SemverBitpack,
                release: Some(42),
                git: IngestGit::Tip {
                    hash: "tip".into(),
                    ordinal: 7,
                },
            },
            IngestPositionRequest {
                scheme: ReleaseAxisScheme::SemverBitpack,
                release: None,
                git: IngestGit::Tip {
                    hash: "tip".into(),
                    ordinal: 7,
                },
            },
            IngestPositionRequest {
                scheme: ReleaseAxisScheme::ReleaseDraft,
                release: None,
                git: IngestGit::Gitless,
            },
        ] {
            let store = store().await;
            let artifact = ArtifactRef::new("mapping-control", "main").unwrap();
            let provenance = IngestProducerState::FreshScope
                .resolve(&declaration)
                .unwrap();
            let mut accepted = candidate(&artifact, declaration.clone(), provenance.position, 'a');
            let mapping = hylla_storage::SnapshotVersion {
                snapshot: accepted.candidate,
                version: declaration
                    .release
                    .map(hylla_model::ReleaseStamp::semver_bitpack)
                    .or_else(|| {
                        provenance
                            .position
                            .git
                            .map(hylla_model::ReleaseStamp::git_ordinal)
                    }),
                label: None,
                git_hash: match &declaration.git {
                    IngestGit::Gitless => None,
                    IngestGit::Tip { hash, .. } => Some(hash.clone()),
                },
            };
            accepted.publication_mapping = Some(mapping.clone());
            for fault in ["hash", "value", "scheme"] {
                let mut refused = accepted.clone();
                let mapping = refused.publication_mapping.as_mut().unwrap();
                match fault {
                    "hash" => mapping.git_hash = Some("wrong-tip".into()),
                    "value" => {
                        mapping.version = Some(hylla_model::ReleaseStamp::semver_bitpack(
                            provenance.position.release.value + 1,
                        ))
                    }
                    "scheme" => mapping.version = Some(hylla_model::ReleaseStamp::git_ordinal(99)),
                    _ => unreachable!(),
                }
                assert!(
                    store.apply_ingest_candidate(refused).await.is_err(),
                    "{fault}"
                );
                assert!(store.ingest_checkpoint(&artifact).await.unwrap().is_none());
                assert_eq!(store.artifact_mutation_epoch(&artifact).await.unwrap(), 0);
                assert_eq!(
                    store.ingest_producer_state(&artifact).await.unwrap(),
                    IngestProducerState::FreshScope
                );
            }
            store
                .apply_ingest_candidate(accepted.clone())
                .await
                .unwrap();
            let mut publish = finalize(&accepted);
            publish.publication_mapping = Some(mapping.clone());
            store
                .finalize_ingest_candidate(publish.clone())
                .await
                .unwrap();
            assert!(
                !store
                    .finalize_ingest_candidate(publish)
                    .await
                    .unwrap()
                    .newly_finalized
            );
            assert_eq!(
                store.snapshot_versions(&artifact).await.unwrap(),
                vec![mapping]
            );
            assert_eq!(
                store.ingest_producer_state(&artifact).await.unwrap(),
                IngestProducerState::Published(provenance)
            );
        }
    }

    #[tokio::test]
    async fn abandon_does_not_consume_an_ingest_count() {
        let store = store().await;
        let artifact = ArtifactRef::new("producer", "main").unwrap();
        let position = IngestProducerState::FreshScope
            .resolve(&declaration())
            .unwrap()
            .position;
        let request = candidate(&artifact, declaration(), position, 'a');
        store.apply_ingest_candidate(request.clone()).await.unwrap();
        store
            .abandon_ingest_candidate(&artifact, request.candidate)
            .await
            .unwrap();
        let state = store.ingest_producer_state(&artifact).await.unwrap();
        assert_eq!(state.resolve(&declaration()).unwrap().position, position);
    }

    #[tokio::test]
    async fn concurrent_candidates_cannot_allocate_two_counts_from_one_base() {
        let store = store().await;
        let artifact = ArtifactRef::new("producer", "main").unwrap();
        let position = IngestProducerState::FreshScope
            .resolve(&declaration())
            .unwrap()
            .position;
        let first = candidate(&artifact, declaration(), position, 'a');
        let second = candidate(&artifact, declaration(), position, 'c');
        let (first, second) = tokio::join!(
            store.apply_ingest_candidate(first),
            store.apply_ingest_candidate(second)
        );
        assert_ne!(first.is_ok(), second.is_ok());
        let checkpoint = store.ingest_checkpoint(&artifact).await.unwrap().unwrap();
        assert_eq!(checkpoint.provenance.position.snapshot.value(), 1);
        assert_eq!(
            store.ingest_producer_state(&artifact).await.unwrap(),
            IngestProducerState::FreshScope
        );
    }

    #[tokio::test]
    async fn failed_head_publication_rolls_back_provenance_and_receipt() {
        let store = store().await;
        let artifact = ArtifactRef::new("producer", "main").unwrap();
        let position = IngestProducerState::FreshScope
            .resolve(&declaration())
            .unwrap()
            .position;
        let request = candidate(&artifact, declaration(), position, 'a');
        store.apply_ingest_candidate(request.clone()).await.unwrap();
        store.conn.execute_batch("CREATE TRIGGER refuse_producer_head BEFORE INSERT ON artifacts BEGIN SELECT RAISE(ABORT, 'publication refused'); END;").await.unwrap();
        assert!(
            store
                .finalize_ingest_candidate(finalize(&request))
                .await
                .is_err()
        );
        assert_eq!(
            store.ingest_producer_state(&artifact).await.unwrap(),
            IngestProducerState::FreshScope
        );
        let checkpoint = store.ingest_checkpoint(&artifact).await.unwrap().unwrap();
        assert_eq!(
            checkpoint.state,
            hylla_storage::IngestCheckpointState::Applied
        );
        assert!(checkpoint.result_receipt.is_none());
    }
}

pub(crate) fn ensure_indexes(conn: &Connection) -> Result<(), SqliteError> {
    for table in ["nodes", "edges"] {
        for axis in ["version", "git", "snapshot"] {
            for endpoint in ["start", "end"] {
                conn.execute_batch(&format!(
                    "CREATE INDEX IF NOT EXISTS idx_{table}_axis_{axis}_{endpoint}
                     ON {table}(scope_kind,artifact_id,branch,{axis}_{endpoint});"
                ))?;
            }
        }
    }
    Ok(())
}

pub(crate) fn row_windows(row: &Row<'_>, offset: usize) -> Result<AxisWindows, SqliteError> {
    Ok(WindowEndpoints {
        version_start: row.get(offset)?,
        version_end: row.get(offset + 1)?,
        git_start: row.get(offset + 2)?,
        git_end: row.get(offset + 3)?,
        snapshot_start: row.get(offset + 4)?,
        snapshot_end: row.get(offset + 5)?,
    }
    .try_into()?)
}
