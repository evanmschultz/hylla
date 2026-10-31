//! Snapshot↔version mapping — the `snapshot_versions` table (SPEC §3.1.2.2,
//! F4 ruling).
//!
//! Persists the durable link from a committed [`Snapshot`] to the release
//! identity it corresponds to: an optional release `version` (packed release
//! `i64`, `NULL` when the artifact has no release notion — §3.1.2.1), an
//! optional display `label`, and the optional source `git_hash`. Written
//! first-owner-wins atomically with ingest finalization and by
//! `hylla_gdd_commit` (V3); read back by the MCP temporal-range resolver (V4)
//! that turns a version/hash range into snapshot bounds.
//!
//! Exact replay is idempotent: re-recording the complete stored mapping returns
//! success without advancing the artifact mutation epoch. Any field mismatch at
//! an existing `(artifact_id, branch, snapshot)` key fails loud with typed
//! [`SqliteError::SnapshotVersionConflict`] and zero writes — a wrong
//! version/hash silently replacing the mapping would poison the time-travel
//! deps-context query §3.1.2 names as its consumer.

use std::str::FromStr;

use hylla_model::{ArtifactRef, ChangeSetError, NodeError, ReleaseStamp, Snapshot, VersionScheme};
use hylla_storage::SnapshotVersion;
use rusqlite::{Connection, TransactionBehavior};

use crate::{
    SqliteError, SqliteStorage,
    artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint},
};

impl SqliteStorage {
    /// Records the first-owner-wins snapshot↔version mapping row for `r`.
    ///
    /// The existing-key read and conditional insert run inside one
    /// `BEGIN IMMEDIATE` transaction. An exact, fully hydrated replay commits
    /// successfully without advancing the mutation epoch. A replay that differs
    /// in any field returns [`SqliteError::SnapshotVersionConflict`] with zero
    /// writes. Nullable `version`/`scheme`/`label`/`git_hash` bind as SQL `NULL`
    /// (never coerced to `0`/`""`).
    ///
    /// NULL-pairing (DL-25) is enforced BY CONSTRUCTION: `version` +
    /// `scheme` are bound from ONE `Option<ReleaseStamp>` — `None` ⇒ both `NULL`,
    /// `Some` ⇒ both non-NULL — so a value-without-scheme (or scheme-without-
    /// value) row cannot be written from this API at all.
    ///
    /// # Errors
    /// [`SqliteError::SnapshotVersionConflict`] if an existing row for
    /// `(artifact_id, branch, snapshot)` differs from the offered mapping;
    /// [`SqliteError::DuplicateGitHash`] if a row for `(artifact_id, branch)`
    /// already carries this non-NULL `git_hash` at a DIFFERENT snapshot
    /// (injective hash->ordinal, DL-82(3));
    /// [`SqliteError::Backend`] on a SQLite driver failure.
    pub async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), SqliteError> {
        // F1 (close-the-class): a durable ArtifactRef-keyed write outside any
        // `ChangeSet::validate` path. An empty-field `r` (pub-field / serde bypass
        // of `ArtifactRef::new`) would mint a phantom mapping row on a `("",
        // branch)` key. Validate the key FIRST through the SAME typed validation
        // path the ChangeSet boundary uses, ZERO writes — never string-matched.
        r.validate().map_err(|e| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        let (r, mapping) = (r.clone(), mapping.clone());
        self.conn
            .with_conn(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                reject_applied_checkpoint(&tx, &r, "record_snapshot_version")?;
                let inserted =
                    record_snapshot_version_in_transaction(&tx, &r, mapping.snapshot, &mapping)?;
                if !inserted {
                    tx.commit()?;
                    return Ok(());
                }
                bump_mutation_epoch(&tx, &r)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Reads replacement work without changing the predecessor's summary.
    pub async fn summary_replacement_due(
        &self,
        scope: &hylla_model::Scope,
        id: &hylla_model::NodeId,
        version: Snapshot,
        at: Snapshot,
    ) -> Result<bool, SqliteError> {
        let (scope, id) = (scope.clone(), id.clone());
        self.conn.with_read(move |conn| {
            let (kind, artifact, branch) = crate::scope_columns(&scope);
            Ok(conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM summary_replacements_due WHERE scope_kind=?1 \
                 AND artifact_id=?2 AND branch=?3 AND node_id=?4 AND version_start=?5 AND invalidated_at<=?6)",
                (kind, artifact, branch, id.as_str(), version.value(), at.value()), |row| row.get(0),
            )?)
        }).await
    }

    /// Reads summary publications without duplicating canonical git identities.
    pub async fn summary_snapshot_sources(
        &self,
        artifact: &ArtifactRef,
    ) -> Result<Vec<hylla_storage::SummarySnapshotSource>, SqliteError> {
        let artifact = artifact.clone();
        self.conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(
                    "SELECT snapshot, source_snapshot FROM summary_snapshot_sources \
                 WHERE artifact_id=?1 AND branch=?2 ORDER BY snapshot",
                )?;
                let rows = statement.query_map(
                    (artifact.artifact_id.as_str(), artifact.branch.as_str()),
                    |row| {
                        Ok(hylla_storage::SummarySnapshotSource {
                            snapshot: Snapshot::new(row.get(0)?),
                            source_snapshot: Snapshot::new(row.get(1)?),
                        })
                    },
                )?;
                let mut result = Vec::new();
                for row in rows {
                    let row = row?;
                    validate_summary_source(conn, &artifact, &row)?;
                    result.push(row);
                }
                Ok(result)
            })
            .await
    }

    /// Reads the git identity of the canonical source, never a synthetic hash.
    pub async fn snapshot_source_git_hash(
        &self,
        artifact: &ArtifactRef,
        snapshot: Snapshot,
    ) -> Result<Option<String>, SqliteError> {
        let artifact = artifact.clone();
        self.conn
            .with_read(move |conn| {
                let source = canonical_source_snapshot(conn, &artifact, snapshot)?;
                Ok(
                    snapshot_version_in_transaction(conn, &artifact, source.value())?
                        .and_then(|mapping| mapping.git_hash),
                )
            })
            .await
    }

    /// Reads every [`SnapshotVersion`] mapping row for `r`, ascending by
    /// snapshot (the natural time order the V4 range resolver walks). Nullable
    /// columns hydrate back to `None`, so a `version: None` write round-trips as
    /// `None`, not `Some(0)`. A non-NULL `version` pairs with its `scheme` into
    /// a [`ReleaseStamp`].
    ///
    /// # Errors
    /// - [`SqliteError::SnapshotVersionSchemeMissing`] (F8) if a row has a
    ///   non-NULL `version` but a NULL `scheme` — a STALE pre-discriminator row
    ///   whose encoding is unknowable; fails LOUD naming re-ingest, NEVER a
    ///   silent scheme default.
    /// - [`SqliteError::CorruptRow`] if `scheme` holds an unknown token, or if
    ///   `version` is NULL while `scheme` is non-NULL (a pairing this API cannot
    ///   write — a hand-corrupted row).
    /// - [`SqliteError::Backend`] on a SQLite driver failure.
    pub async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, SqliteError> {
        let r = r.clone();
        self.conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT snapshot, version, scheme, label, git_hash FROM snapshot_versions
                 WHERE artifact_id = ?1 AND branch = ?2 ORDER BY snapshot ASC",
                )?;
                let mut rows = stmt.query((r.artifact_id.as_str(), r.branch.as_str()))?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(hydrate_snapshot_version(row, &r)?);
                }
                Ok(out)
            })
            .await
    }
}

fn validate_summary_source(
    conn: &Connection,
    artifact: &ArtifactRef,
    source: &hylla_storage::SummarySnapshotSource,
) -> Result<(), SqliteError> {
    validate_mapping_snapshot(source.snapshot.value(), artifact)?;
    validate_mapping_snapshot(source.source_snapshot.value(), artifact)?;
    let chained: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM summary_snapshot_sources WHERE artifact_id=?1 \
         AND branch=?2 AND snapshot=?3)",
        (
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            source.source_snapshot.value(),
        ),
        |row| row.get(0),
    )?;
    let published: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM structural_publications WHERE artifact_id=?1 AND branch=?2 AND snapshot=?3)",
        (artifact.artifact_id.as_str(), artifact.branch.as_str(), source.source_snapshot.value()),
        |row| row.get(0),
    )?;
    if let Some(checkpoint) = crate::ingest_checkpoint::checkpoint_in_transaction(conn, artifact)?
        && checkpoint.candidate_snapshot == source.source_snapshot
    {
        if checkpoint.state != hylla_storage::IngestCheckpointState::Finalized {
            return Err(mapping_conflict(artifact, source.snapshot));
        }
        if let Some(mapping) = checkpoint.publication_mapping.as_ref() {
            require_snapshot_version_in_transaction(
                conn,
                artifact,
                source.source_snapshot,
                mapping,
            )?;
        }
    }
    let mapping_required: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM structural_publications WHERE artifact_id=?1 AND branch=?2 AND snapshot=?3 AND mapping_required=1)",
        (artifact.artifact_id.as_str(), artifact.branch.as_str(), source.source_snapshot.value()),
        |row| row.get(0),
    )?;
    if mapping_required
        && snapshot_version_in_transaction(conn, artifact, source.source_snapshot.value())?
            .is_none()
    {
        return Err(mapping_conflict(artifact, source.snapshot));
    }
    if source.snapshot <= source.source_snapshot
        || chained
        || (!published
            && snapshot_version_in_transaction(conn, artifact, source.source_snapshot.value())?
                .is_none())
        || snapshot_version_in_transaction(conn, artifact, source.snapshot.value())?.is_some()
    {
        return Err(SqliteError::SnapshotVersionConflict {
            artifact: artifact.clone(),
            snapshot: source.snapshot.value(),
        });
    }
    Ok(())
}

pub(crate) fn canonical_source_snapshot(
    conn: &Connection,
    artifact: &ArtifactRef,
    snapshot: Snapshot,
) -> Result<Snapshot, SqliteError> {
    let mut statement = conn.prepare(
        "SELECT source_snapshot FROM summary_snapshot_sources \
         WHERE artifact_id=?1 AND branch=?2 AND snapshot=?3",
    )?;
    let mut rows = statement.query((
        artifact.artifact_id.as_str(),
        artifact.branch.as_str(),
        snapshot.value(),
    ))?;
    let Some(row) = rows.next()? else {
        return Ok(snapshot);
    };
    let source = hylla_storage::SummarySnapshotSource {
        snapshot,
        source_snapshot: Snapshot::new(row.get(0)?),
    };
    validate_summary_source(conn, artifact, &source)?;
    Ok(source.source_snapshot)
}

pub(crate) fn record_summary_source(
    conn: &Connection,
    artifact: &ArtifactRef,
    source: &hylla_storage::SummarySnapshotSource,
) -> Result<(), SqliteError> {
    validate_summary_source(conn, artifact, source)?;
    conn.execute(
        "INSERT INTO summary_snapshot_sources (artifact_id, branch, snapshot, source_snapshot) \
         VALUES (?1, ?2, ?3, ?4)",
        (
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            source.snapshot.value(),
            source.source_snapshot.value(),
        ),
    )?;
    Ok(())
}

/// Inserts or exactly verifies one mapping inside a caller-owned transaction.
///
/// The caller owns locking, gating, epoch accounting, and commit. This helper
/// deliberately bypasses the public `Applied` checkpoint gate so ingest
/// finalization can publish mapping, receipt, epoch, and HEAD atomically.
/// `Ok(true)` means this transaction inserted the row; `Ok(false)` means an
/// exact fully hydrated row already existed.
pub(crate) fn record_snapshot_version_in_transaction(
    tx: &Connection,
    artifact: &ArtifactRef,
    candidate: Snapshot,
    mapping: &SnapshotVersion,
) -> Result<bool, SqliteError> {
    validate_mapping_identity(artifact, candidate, mapping)?;
    let summary_only: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM summary_snapshot_sources WHERE artifact_id=?1 AND branch=?2 AND snapshot=?3)",
        (artifact.artifact_id.as_str(), artifact.branch.as_str(), candidate.value()), |row| row.get(0),
    )?;
    if summary_only {
        return Err(mapping_conflict(artifact, candidate));
    }
    if let Some(existing) = snapshot_version_in_transaction(tx, artifact, mapping.snapshot.value())?
    {
        if existing == *mapping {
            return Ok(false);
        }
        return Err(mapping_conflict(artifact, mapping.snapshot));
    }

    // The pre-read gives callers a typed injectivity failure; the partial
    // UNIQUE index remains the structural race backstop.
    if let Some(hash) = mapping.git_hash.as_deref()
        && let Some(existing_snapshot) =
            duplicate_git_hash_snapshot(tx, artifact, hash, mapping.snapshot)?
    {
        return Err(SqliteError::DuplicateGitHash {
            artifact: artifact.clone(),
            git_hash: hash.to_owned(),
            existing_snapshot,
        });
    }

    // One Option drives both columns: broken version/scheme pairing is
    // unrepresentable through this write boundary.
    let version = mapping.version.as_ref().map(|stamp| stamp.value);
    let scheme = mapping.version.as_ref().map(|stamp| stamp.scheme.as_str());
    let affected = match crate::conn::returned_rows(
        tx,
        "INSERT INTO snapshot_versions
                (artifact_id, branch, snapshot, version, scheme, label, git_hash)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
             ON CONFLICT(artifact_id, branch, snapshot) DO NOTHING
             RETURNING snapshot",
        (
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            mapping.snapshot.value(),
            version,
            scheme,
            mapping.label.as_deref(),
            mapping.git_hash.as_deref(),
        ),
    ) {
        Ok(affected) => affected,
        Err(error) => {
            // A hard error is not the snapshot PK because that conflict is
            // ignored above. Re-read the only modeled UNIQUE race without
            // string-matching driver text; propagate any other backend error.
            if let Some(hash) = mapping.git_hash.as_deref()
                && let Some(existing_snapshot) =
                    duplicate_git_hash_snapshot(tx, artifact, hash, mapping.snapshot)?
            {
                return Err(SqliteError::DuplicateGitHash {
                    artifact: artifact.clone(),
                    git_hash: hash.to_owned(),
                    existing_snapshot,
                });
            }
            return Err(error);
        }
    };
    if affected != 1 {
        return Err(mapping_conflict(artifact, mapping.snapshot));
    }
    Ok(true)
}

/// Requires a finalized publication mapping to remain exactly durable.
pub(crate) fn require_snapshot_version_in_transaction(
    tx: &Connection,
    artifact: &ArtifactRef,
    candidate: Snapshot,
    mapping: &SnapshotVersion,
) -> Result<(), SqliteError> {
    validate_mapping_identity(artifact, candidate, mapping)?;
    match snapshot_version_in_transaction(tx, artifact, candidate.value())? {
        Some(existing) if existing == *mapping => Ok(()),
        Some(_) | None => Err(mapping_conflict(artifact, candidate)),
    }
}

fn snapshot_version_in_transaction(
    tx: &Connection,
    artifact: &ArtifactRef,
    snapshot: i64,
) -> Result<Option<SnapshotVersion>, SqliteError> {
    let mut stmt = tx.prepare(
        "SELECT snapshot, version, scheme, label, git_hash
             FROM snapshot_versions
             WHERE artifact_id = ?1 AND branch = ?2 AND snapshot = ?3",
    )?;
    let mut rows = stmt.query((
        artifact.artifact_id.as_str(),
        artifact.branch.as_str(),
        snapshot,
    ))?;
    let existing = match rows.next()? {
        Some(row) => Some(hydrate_snapshot_version(row, artifact)?),
        None => None,
    };
    if rows.next()?.is_some() {
        return Err(SqliteError::CorruptRow(format!(
            "multiple snapshot_versions rows for {artifact} at snapshot {snapshot}"
        )));
    }
    Ok(existing)
}

pub(crate) fn duplicate_git_hash_snapshot(
    tx: &Connection,
    artifact: &ArtifactRef,
    hash: &str,
    snapshot: Snapshot,
) -> Result<Option<i64>, SqliteError> {
    let mut stmt = tx.prepare(
        "SELECT snapshot FROM snapshot_versions
             WHERE artifact_id = ?1 AND branch = ?2 AND git_hash = ?3
               AND snapshot <> ?4 LIMIT 1",
    )?;
    let mut rows = stmt.query((
        artifact.artifact_id.as_str(),
        artifact.branch.as_str(),
        hash,
        snapshot.value(),
    ))?;
    Ok(match rows.next()? {
        Some(row) => Some(row.get(0)?),
        None => None,
    })
}

fn validate_mapping_identity(
    artifact: &ArtifactRef,
    candidate: Snapshot,
    mapping: &SnapshotVersion,
) -> Result<(), SqliteError> {
    validate_mapping_snapshot(candidate.value(), artifact)?;
    validate_mapping_snapshot(mapping.snapshot.value(), artifact)?;
    if mapping.snapshot != candidate {
        return Err(SqliteError::CorruptRow(format!(
            "snapshot-version mapping for {artifact} names snapshot {}, expected candidate {}",
            mapping.snapshot.value(),
            candidate.value()
        )));
    }
    Ok(())
}

fn mapping_conflict(artifact: &ArtifactRef, snapshot: Snapshot) -> SqliteError {
    SqliteError::SnapshotVersionConflict {
        artifact: artifact.clone(),
        snapshot: snapshot.value(),
    }
}

fn hydrate_snapshot_version(
    row: &rusqlite::Row<'_>,
    artifact: &ArtifactRef,
) -> Result<SnapshotVersion, SqliteError> {
    let snapshot: i64 = row.get(0)?;
    validate_mapping_snapshot(snapshot, artifact)?;
    let version: Option<i64> = row.get(1)?;
    let scheme: Option<String> = row.get(2)?;
    let label: Option<String> = row.get(3)?;
    let git_hash: Option<String> = row.get(4)?;
    let version = match (version, scheme) {
        (None, None) => None,
        (Some(value), Some(scheme)) => {
            let scheme = VersionScheme::from_str(&scheme).map_err(|e| {
                SqliteError::CorruptRow(format!(
                    "snapshot_versions row for {artifact} at snapshot {snapshot}: {e}"
                ))
            })?;
            Some(ReleaseStamp { scheme, value })
        }
        // F8: a version with no scheme is a stale pre-discriminator row.
        (Some(_), None) => {
            return Err(SqliteError::SnapshotVersionSchemeMissing {
                artifact: artifact.clone(),
                snapshot,
            });
        }
        // A scheme with no version is a pairing this API never writes.
        (None, Some(scheme)) => {
            return Err(SqliteError::CorruptRow(format!(
                "snapshot_versions row for {artifact} at snapshot {snapshot} has scheme \
                 {scheme:?} but a NULL version"
            )));
        }
    };
    Ok(SnapshotVersion {
        snapshot: Snapshot::new(snapshot),
        version,
        label,
        git_hash,
    })
}

/// Rejects values that cannot name committed snapshot↔release identity while
/// retaining DL-71's nonnegative unscaled band-0 compatibility.
fn validate_mapping_snapshot(snapshot: i64, artifact: &ArtifactRef) -> Result<(), SqliteError> {
    if snapshot < 0 || (snapshot >= Snapshot::SCALE && snapshot % Snapshot::SCALE != 0) {
        return Err(SqliteError::SnapshotVersionNotCommitted {
            artifact: artifact.clone(),
            snapshot,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use pretty_assertions::assert_eq;
    use tokio::sync::Barrier;

    use super::*;

    #[tokio::test]
    async fn summary_reference_missing_source_refuses_without_a_row() {
        let storage = store().await;
        let artifact = artifact();
        let a = artifact.clone();
        storage
            .conn
            .with_conn(move |conn| {
                assert!(matches!(
                    record_summary_source(
                        conn,
                        &a,
                        &hylla_storage::SummarySnapshotSource {
                            snapshot: Snapshot::committed(2).unwrap(),
                            source_snapshot: Snapshot::committed(1).unwrap(),
                        }
                    ),
                    Err(SqliteError::SnapshotVersionConflict { .. })
                ));
                Ok(())
            })
            .await
            .unwrap();
        assert!(
            storage
                .summary_snapshot_sources(&artifact)
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn summary_reference_resolves_canonical_hash_and_rejects_chains_and_scope_drift() {
        let storage = store().await;
        let artifact = artifact();
        let first = Snapshot::committed(1).unwrap();
        let second = Snapshot::committed(2).unwrap();
        let third = Snapshot::committed(3).unwrap();
        storage
            .record_snapshot_version(
                &artifact,
                &SnapshotVersion {
                    snapshot: first,
                    version: None,
                    label: None,
                    git_hash: Some("canonical".into()),
                },
            )
            .await
            .unwrap();
        let a = artifact.clone();
        storage
            .conn
            .with_conn(move |conn| {
                record_summary_source(
                    conn,
                    &a,
                    &hylla_storage::SummarySnapshotSource {
                        snapshot: second,
                        source_snapshot: first,
                    },
                )?;
                assert!(
                    record_summary_source(
                        conn,
                        &a,
                        &hylla_storage::SummarySnapshotSource {
                            snapshot: third,
                            source_snapshot: second,
                        }
                    )
                    .is_err()
                );
                let foreign = ArtifactRef::new(a.artifact_id.as_str(), "foreign").unwrap();
                assert!(
                    record_summary_source(
                        conn,
                        &foreign,
                        &hylla_storage::SummarySnapshotSource {
                            snapshot: third,
                            source_snapshot: first,
                        }
                    )
                    .is_err()
                );
                Ok(())
            })
            .await
            .unwrap();
        assert_eq!(storage.snapshot_versions(&artifact).await.unwrap().len(), 1);
        assert_eq!(
            storage.summary_snapshot_sources(&artifact).await.unwrap(),
            vec![hylla_storage::SummarySnapshotSource {
                snapshot: second,
                source_snapshot: first
            },]
        );
        assert_eq!(
            storage
                .snapshot_source_git_hash(&artifact, second)
                .await
                .unwrap()
                .as_deref(),
            Some("canonical")
        );
        assert!(matches!(
            storage
                .record_snapshot_version(
                    &artifact,
                    &SnapshotVersion {
                        snapshot: second,
                        version: None,
                        label: None,
                        git_hash: Some("other".into()),
                    }
                )
                .await
                .unwrap_err(),
            SqliteError::SnapshotVersionConflict { .. }
        ));
        assert!(matches!(
            storage
                .record_snapshot_version(
                    &artifact,
                    &SnapshotVersion {
                        snapshot: third,
                        version: None,
                        label: None,
                        git_hash: Some("canonical".into()),
                    }
                )
                .await
                .unwrap_err(),
            SqliteError::DuplicateGitHash { .. }
        ));
    }

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    async fn mapping_row_count(storage: &SqliteStorage, artifact: &ArtifactRef) -> i64 {
        let mut rows = storage
            .conn
            .query(
                "SELECT COUNT(*) FROM snapshot_versions
                 WHERE artifact_id = ?1 AND branch = ?2",
                (artifact.artifact_id.as_str(), artifact.branch.as_str()),
            )
            .await
            .expect("mapping count query");
        rows.next()
            .await
            .expect("mapping count row")
            .expect("mapping count exists")
            .get(0)
            .expect("mapping count")
    }

    #[tokio::test]
    async fn record_then_read_back_exact_row_including_null_version() {
        let storage = store().await;
        let r = artifact();

        // A SemverBitpack row at committed band 2.
        let full = SnapshotVersion {
            snapshot: Snapshot::committed(2).expect("committed(2)"),
            version: Some(ReleaseStamp::semver_bitpack(42)),
            label: Some("v1.2.3".into()),
            git_hash: Some("deadbeef".into()),
        };
        storage
            .record_snapshot_version(&r, &full)
            .await
            .expect("record full row");

        // A GitOrdinal row at band 3 — proves the scheme round-trips distinctly
        // from SemverBitpack (a small ordinal value, differently interpreted).
        let ordinal = SnapshotVersion {
            snapshot: Snapshot::committed(3).expect("committed(3)"),
            version: Some(ReleaseStamp::git_ordinal(3)),
            label: None,
            git_hash: Some("beefcafe".into()),
        };
        storage
            .record_snapshot_version(&r, &ordinal)
            .await
            .expect("record git-ordinal row");

        // A version-NULL row (artifact with no release notion, §3.1.2.1) at a
        // later snapshot — proves NULL round-trips as None, never Some(0), and
        // its scheme column stays NULL (pairing).
        let null_version = SnapshotVersion {
            snapshot: Snapshot::committed(4).expect("committed(4)"),
            version: None,
            label: None,
            git_hash: Some("cafef00d".into()),
        };
        storage
            .record_snapshot_version(&r, &null_version)
            .await
            .expect("record null-version row");

        let rows = storage.snapshot_versions(&r).await.expect("read back");
        // Ascending by snapshot: full (2), ordinal (3), null_version (4).
        assert_eq!(rows, vec![full, ordinal, null_version]);
    }

    #[tokio::test]
    async fn exact_replay_is_idempotent_without_epoch_bump() {
        let storage = store().await;
        let r = artifact();
        let original = SnapshotVersion {
            snapshot: Snapshot::committed(2).expect("committed(2)"),
            version: Some(ReleaseStamp::semver_bitpack(42)),
            label: Some("v1.2.3".into()),
            git_hash: Some("deadbeef".into()),
        };
        storage
            .record_snapshot_version(&r, &original)
            .await
            .expect("first record");
        assert_eq!(storage.artifact_mutation_epoch(&r).await.unwrap(), 1);

        storage
            .record_snapshot_version(&r, &original)
            .await
            .expect("exact replay is idempotent");

        assert_eq!(
            storage.artifact_mutation_epoch(&r).await.unwrap(),
            1,
            "exact replay must not advance the mutation epoch"
        );
        assert_eq!(mapping_row_count(&storage, &r).await, 1);
        assert_eq!(storage.snapshot_versions(&r).await.unwrap(), vec![original]);
    }

    #[tokio::test]
    async fn record_rejects_negative_snapshot_before_any_write_or_epoch() {
        let storage = store().await;
        let r = artifact();
        let offered = SnapshotVersion {
            snapshot: Snapshot::new(-1),
            version: None,
            label: None,
            git_hash: None,
        };

        let err = storage
            .record_snapshot_version(&r, &offered)
            .await
            .expect_err("negative mapping snapshot must be rejected");
        assert!(matches!(
            err,
            SqliteError::SnapshotVersionNotCommitted { artifact, snapshot }
                if artifact == r && snapshot == -1
        ));
        assert_eq!(mapping_row_count(&storage, &r).await, 0);
        assert_eq!(storage.artifact_mutation_epoch(&r).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn record_rejects_actual_working_snapshot_before_any_write_or_epoch() {
        let storage = store().await;
        let r = artifact();
        let snapshot = Snapshot::working(1, 1).expect("working snapshot");
        let offered = SnapshotVersion {
            snapshot,
            version: None,
            label: None,
            git_hash: None,
        };

        let err = storage
            .record_snapshot_version(&r, &offered)
            .await
            .expect_err("working-band mapping snapshot must be rejected");
        assert!(matches!(
            err,
            SqliteError::SnapshotVersionNotCommitted { artifact, snapshot: value }
                if artifact == r && value == snapshot.value()
        ));
        assert_eq!(mapping_row_count(&storage, &r).await, 0);
        assert_eq!(storage.artifact_mutation_epoch(&r).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn record_accepts_legacy_raw_band_zero_and_committed_boundary() {
        let storage = store().await;
        let r = artifact();
        let raw_band_zero = SnapshotVersion {
            snapshot: Snapshot::new(Snapshot::SCALE - 1),
            version: None,
            label: None,
            git_hash: None,
        };
        let committed_boundary = SnapshotVersion {
            snapshot: Snapshot::committed(1).expect("committed boundary"),
            version: None,
            label: None,
            git_hash: None,
        };

        storage
            .record_snapshot_version(&r, &raw_band_zero)
            .await
            .expect("DL-71 raw band-0 mapping remains valid");
        storage
            .record_snapshot_version(&r, &committed_boundary)
            .await
            .expect("exact committed boundary remains valid");

        assert_eq!(
            storage.snapshot_versions(&r).await.unwrap(),
            vec![raw_band_zero, committed_boundary]
        );
        assert_eq!(storage.artifact_mutation_epoch(&r).await.unwrap(), 2);
    }

    #[tokio::test]
    async fn stored_noncommitted_snapshots_fail_with_the_mapping_typed_error() {
        for snapshot in [-1, Snapshot::working(1, 1).unwrap().value()] {
            let storage = store().await;
            let r = artifact();
            storage
                .conn
                .execute(
                    "INSERT INTO snapshot_versions
                        (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                     VALUES (?1, ?2, ?3, NULL, NULL, NULL, NULL)",
                    (r.artifact_id.as_str(), r.branch.as_str(), snapshot),
                )
                .await
                .expect("seed corrupt mapping row");

            let err = storage
                .snapshot_versions(&r)
                .await
                .expect_err("stored noncommitted mapping snapshot must fail loud");
            assert!(matches!(
                &err,
                SqliteError::SnapshotVersionNotCommitted { artifact, snapshot: value }
                    if artifact == &r && *value == snapshot
            ));
            assert!(matches!(
                hylla_storage::StorageError::from(err),
                hylla_storage::StorageError::SnapshotVersionNotCommitted { artifact, snapshot: value }
                    if artifact == r && value == snapshot
            ));
        }
    }

    #[tokio::test]
    async fn same_key_field_mismatches_are_typed_conflicts_without_epoch_bump() {
        let storage = store().await;
        let r = artifact();
        let original = SnapshotVersion {
            snapshot: Snapshot::committed(2).expect("committed(2)"),
            version: Some(ReleaseStamp::semver_bitpack(42)),
            label: Some("v1.2.3".into()),
            git_hash: Some("deadbeef".into()),
        };
        storage
            .record_snapshot_version(&r, &original)
            .await
            .expect("first record");

        let differing = [
            SnapshotVersion {
                version: Some(ReleaseStamp::semver_bitpack(99)),
                ..original.clone()
            },
            SnapshotVersion {
                version: Some(ReleaseStamp::git_ordinal(42)),
                ..original.clone()
            },
            SnapshotVersion {
                label: Some("WRONG".into()),
                ..original.clone()
            },
            SnapshotVersion {
                git_hash: Some("f00dcafe".into()),
                ..original.clone()
            },
        ];
        for offered in differing {
            let err = storage
                .record_snapshot_version(&r, &offered)
                .await
                .expect_err("any differing field at the occupied key must conflict");
            assert!(matches!(
                err,
                SqliteError::SnapshotVersionConflict { artifact, snapshot }
                    if artifact == r && snapshot == original.snapshot.value()
            ));
        }

        // Fail-loud never overwrote: the original row is byte-intact.
        let rows = storage.snapshot_versions(&r).await.expect("read back");
        assert_eq!(rows, vec![original]);
        assert_eq!(
            storage.artifact_mutation_epoch(&r).await.unwrap(),
            1,
            "conflicting replays must not advance the mutation epoch"
        );
        assert_eq!(mapping_row_count(&storage, &r).await, 1);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_identical_independent_handles_converge_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("mapping-identical-replay.db");
        let first = SqliteStorage::open_local_waiting(&path).await;
        first.ensure_schema().await.expect("ensure schema");
        let second = SqliteStorage::open_local_waiting(&path).await;
        let r = artifact();
        let offered = SnapshotVersion {
            snapshot: Snapshot::committed(2).expect("committed(2)"),
            version: Some(ReleaseStamp::semver_bitpack(42)),
            label: Some("v1.2.3".into()),
            git_hash: Some("deadbeef".into()),
        };
        let barrier = Arc::new(Barrier::new(2));
        let first_barrier = Arc::clone(&barrier);
        let second_barrier = Arc::clone(&barrier);
        let first_offer = offered.clone();
        let second_offer = offered.clone();
        let (first_result, second_result) = tokio::join!(
            async {
                first_barrier.wait().await;
                first.record_snapshot_version(&r, &first_offer).await
            },
            async {
                second_barrier.wait().await;
                second.record_snapshot_version(&r, &second_offer).await
            }
        );

        first_result.expect("first identical offer");
        second_result.expect("second identical offer");
        assert_eq!(mapping_row_count(&first, &r).await, 1);
        assert_eq!(first.artifact_mutation_epoch(&r).await.unwrap(), 1);
        assert_eq!(first.snapshot_versions(&r).await.unwrap(), vec![offered]);
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn concurrent_conflicting_independent_handles_have_one_owner() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("mapping-conflicting-replay.db");
        let first = SqliteStorage::open_local_waiting(&path).await;
        first.ensure_schema().await.expect("ensure schema");
        let second = SqliteStorage::open_local_waiting(&path).await;
        let r = artifact();
        let first_offer = SnapshotVersion {
            snapshot: Snapshot::committed(2).expect("committed(2)"),
            version: Some(ReleaseStamp::semver_bitpack(42)),
            label: Some("first".into()),
            git_hash: Some("deadbeef".into()),
        };
        let second_offer = SnapshotVersion {
            version: Some(ReleaseStamp::git_ordinal(42)),
            label: Some("second".into()),
            git_hash: Some("f00dcafe".into()),
            ..first_offer.clone()
        };
        let barrier = Arc::new(Barrier::new(2));
        let first_barrier = Arc::clone(&barrier);
        let second_barrier = Arc::clone(&barrier);
        let (first_result, second_result) = tokio::join!(
            async {
                first_barrier.wait().await;
                first.record_snapshot_version(&r, &first_offer).await
            },
            async {
                second_barrier.wait().await;
                second.record_snapshot_version(&r, &second_offer).await
            }
        );
        let winner = match (first_result, second_result) {
            (Ok(()), Err(SqliteError::SnapshotVersionConflict { artifact, snapshot })) => {
                assert_eq!(artifact, r);
                assert_eq!(snapshot, first_offer.snapshot.value());
                first_offer
            }
            (Err(SqliteError::SnapshotVersionConflict { artifact, snapshot }), Ok(())) => {
                assert_eq!(artifact, r);
                assert_eq!(snapshot, second_offer.snapshot.value());
                second_offer
            }
            pair => panic!("expected exactly one Ok and one typed conflict, got {pair:?}"),
        };

        assert_eq!(mapping_row_count(&first, &r).await, 1);
        assert_eq!(first.artifact_mutation_epoch(&r).await.unwrap(), 1);
        assert_eq!(first.snapshot_versions(&r).await.unwrap(), vec![winner]);
    }

    /// F1 injectivity (sol BLOCKER): recording the SAME `git_hash` at a DIFFERENT
    /// snapshot through this PUBLIC ingest door is a typed
    /// [`SqliteError::DuplicateGitHash`] with ZERO second write — the hash->ordinal
    /// mapping stays injective at every write door, not just `promote_working`.
    /// Without the pre-read this door mapped one commit to two ordinals, which
    /// `resolve_git_hash` resolves by silent first-match (release) / panic (debug).
    #[tokio::test]
    async fn record_same_git_hash_at_different_snapshot_is_duplicate_git_hash() {
        let storage = store().await;
        let r = artifact();
        let first = SnapshotVersion {
            snapshot: Snapshot::committed(2).expect("committed(2)"),
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
        };
        storage
            .record_snapshot_version(&r, &first)
            .await
            .expect("first record");
        let dup = SnapshotVersion {
            snapshot: Snapshot::committed(3).expect("committed(3)"),
            version: None,
            label: None,
            git_hash: Some("deadbeef".into()),
        };
        let err = storage
            .record_snapshot_version(&r, &dup)
            .await
            .expect_err("same hash at a different snapshot must be a DuplicateGitHash");
        assert!(matches!(
            err,
            SqliteError::DuplicateGitHash { artifact, git_hash, existing_snapshot }
                if artifact == r
                    && git_hash == "deadbeef"
                    && existing_snapshot == Snapshot::committed(2).unwrap().value()
        ));
        // Fail-loud never wrote the second row: only the original hash row exists.
        let rows = storage.snapshot_versions(&r).await.expect("read back");
        assert_eq!(rows, vec![first]);
    }

    /// F1 partial-index scope: multiple HASHLESS (`git_hash: None`) rows at
    /// distinct snapshots coexist — the injective constraint applies ONLY to
    /// non-NULL hashes (mode-2 / no-release promotes leave many NULL-hash rows).
    #[tokio::test]
    async fn multiple_hashless_rows_are_not_a_duplicate() {
        let storage = store().await;
        let r = artifact();
        for band in 2..=4 {
            let rec = SnapshotVersion {
                snapshot: Snapshot::committed(band).expect("committed"),
                version: None,
                label: None,
                git_hash: None,
            };
            storage
                .record_snapshot_version(&r, &rec)
                .await
                .expect("hashless rows never collide");
        }
        assert_eq!(storage.snapshot_versions(&r).await.unwrap().len(), 3);
    }

    /// F1 structural backstop: `ensure_schema` FAILS LOUD on a pre-existing db
    /// that already carries duplicate `git_hash` rows (written before the doors
    /// were guarded) — the partial UNIQUE INDEX cannot be built, so the migration
    /// surfaces the corruption rather than silently accepting a non-injective map.
    #[tokio::test]
    async fn ensure_schema_fails_loud_over_preexisting_duplicate_git_hash() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                r#"
                CREATE TABLE snapshot_versions (
                    artifact_id TEXT NOT NULL,
                    branch TEXT NOT NULL,
                    snapshot INTEGER NOT NULL,
                    version INTEGER,
                    scheme TEXT,
                    label TEXT,
                    git_hash TEXT,
                    PRIMARY KEY (artifact_id, branch, snapshot)
                );
                INSERT INTO snapshot_versions (artifact_id, branch, snapshot, git_hash)
                    VALUES ('github.com/me/foo', 'main', 2000000, 'deadbeef');
                INSERT INTO snapshot_versions (artifact_id, branch, snapshot, git_hash)
                    VALUES ('github.com/me/foo', 'main', 3000000, 'deadbeef');
                "#,
            )
            .await
            .expect("seed dup-hash pre-existing table");
        storage
            .ensure_schema()
            .await
            .expect_err("a pre-existing duplicate git_hash must fail the unique-index migration");
    }

    #[tokio::test]
    async fn same_snapshot_different_branch_is_not_a_conflict() {
        // The PK is (artifact_id, branch, snapshot): the same snapshot on a
        // DIFFERENT branch is a distinct key, not a conflict.
        let storage = store().await;
        let main = artifact();
        let dev = ArtifactRef::new("github.com/me/foo", "dev").unwrap();
        let rec = SnapshotVersion {
            snapshot: Snapshot::committed(1).expect("committed(1)"),
            version: Some(ReleaseStamp::semver_bitpack(1)),
            label: None,
            git_hash: None,
        };
        storage
            .record_snapshot_version(&main, &rec)
            .await
            .expect("main");
        storage
            .record_snapshot_version(&dev, &rec)
            .await
            .expect("same snapshot on a different branch is a distinct key");
        assert_eq!(
            storage.snapshot_versions(&main).await.unwrap(),
            vec![rec.clone()]
        );
        assert_eq!(storage.snapshot_versions(&dev).await.unwrap(), vec![rec]);
    }

    #[tokio::test]
    async fn snapshot_versions_on_absent_artifact_is_empty_not_error() {
        let storage = store().await;
        let rows = storage
            .snapshot_versions(&artifact())
            .await
            .expect("absent artifact reads empty, never errors");
        assert!(rows.is_empty());
    }

    /// Additive-ALTER upgrade (acceptance item 3): a db shaped with a
    /// `snapshot_versions` table that PREDATES the `scheme` column — carrying a
    /// version-NULL row — gains the column via `ensure_schema` WITHOUT touching
    /// the existing row, and the version-NULL row still reads back (both columns
    /// NULL ⇒ `version: None`). Mirrors the ENRICHMENT_COLUMNS ALTER precedent.
    #[tokio::test]
    async fn ensure_schema_adds_scheme_column_to_preexisting_table_touching_zero_rows() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");

        // A pre-scheme snapshot_versions table with one version-NULL row.
        storage
            .conn
            .execute_batch(
                r#"
                CREATE TABLE snapshot_versions (
                    artifact_id TEXT NOT NULL,
                    branch TEXT NOT NULL,
                    snapshot INTEGER NOT NULL,
                    version INTEGER,
                    label TEXT,
                    git_hash TEXT,
                    PRIMARY KEY (artifact_id, branch, snapshot)
                );
                INSERT INTO snapshot_versions (artifact_id, branch, snapshot, version, git_hash)
                    VALUES ('github.com/me/foo', 'main', 1000000, NULL, 'cafef00d');
                "#,
            )
            .await
            .expect("seed pre-scheme table");

        storage
            .ensure_schema()
            .await
            .expect("ensure_schema upgrade");

        // scheme column now present.
        let mut has = false;
        let mut cols = storage
            .conn
            .query(
                "SELECT name FROM pragma_table_info('snapshot_versions')",
                (),
            )
            .await
            .expect("pragma");
        while let Some(row) = cols.next().await.expect("row") {
            if row.get::<String>(0).expect("name") == "scheme" {
                has = true;
            }
        }
        assert!(has, "ensure_schema must ADD COLUMN scheme");

        // The pre-existing version-NULL row is untouched and still hydrates.
        let rows = storage
            .snapshot_versions(&artifact())
            .await
            .expect("read back post-upgrade");
        assert_eq!(rows.len(), 1, "the one seeded row survives the ALTER");
        assert_eq!(
            rows[0].version, None,
            "version-NULL row reads None post-ALTER"
        );
        assert_eq!(rows[0].git_hash, Some("cafef00d".into()));

        // Idempotent: a second ensure_schema does not re-add the column (would
        // be a hard SQLite error) — the presence check is load-bearing.
        storage
            .ensure_schema()
            .await
            .expect("second ensure_schema is idempotent over the ALTER");
    }

    /// F8 fail-loud (acceptance item 4): a STALE pre-discriminator row — version
    /// NON-NULL, scheme NULL — is UNINTERPRETABLE, so hydration returns the
    /// typed [`SqliteError::SnapshotVersionSchemeMissing`] naming re-ingest,
    /// NEVER a silent scheme default. Hand-seeded because the write API cannot
    /// produce this pairing.
    #[tokio::test]
    async fn stale_version_without_scheme_row_is_typed_fail_loud() {
        let storage = store().await; // full schema, scheme column present
        let r = artifact();

        // Hand-corrupt: version present, scheme NULL (the pre-discriminator
        // shape a live upgrade leaves behind).
        storage
            .conn
            .execute(
                "INSERT INTO snapshot_versions
                    (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                 VALUES (?1, ?2, ?3, ?4, NULL, NULL, NULL)",
                (
                    r.artifact_id.as_str(),
                    r.branch.as_str(),
                    Snapshot::committed(2).unwrap().value(),
                    42_i64,
                ),
            )
            .await
            .expect("seed stale pre-scheme row");

        let offered = SnapshotVersion {
            snapshot: Snapshot::committed(2).unwrap(),
            version: Some(ReleaseStamp::semver_bitpack(42)),
            label: None,
            git_hash: None,
        };
        let replay_err = storage
            .record_snapshot_version(&r, &offered)
            .await
            .expect_err("replay must fully hydrate and reject the stale stored row");
        assert!(matches!(
            replay_err,
            SqliteError::SnapshotVersionSchemeMissing { artifact, snapshot }
                if artifact == r && snapshot == Snapshot::committed(2).unwrap().value()
        ));
        assert_eq!(
            storage.artifact_mutation_epoch(&r).await.unwrap(),
            0,
            "failed replay hydration must not advance the mutation epoch"
        );

        let err = storage
            .snapshot_versions(&r)
            .await
            .expect_err("a version-without-scheme row must fail loud");
        assert!(matches!(
            err,
            SqliteError::SnapshotVersionSchemeMissing { artifact, snapshot }
                if artifact == r && snapshot == Snapshot::committed(2).unwrap().value()
        ));
    }

    /// A stored `scheme` token that names no known [`VersionScheme`] is a
    /// [`SqliteError::CorruptRow`], never a silent default — locks the FromStr
    /// fail-loud through the hydration path.
    #[tokio::test]
    async fn unknown_scheme_token_is_corrupt_row() {
        let storage = store().await;
        let r = artifact();
        storage
            .conn
            .execute(
                "INSERT INTO snapshot_versions
                    (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                 VALUES (?1, ?2, ?3, ?4, 'calver', NULL, NULL)",
                (
                    r.artifact_id.as_str(),
                    r.branch.as_str(),
                    Snapshot::committed(2).unwrap().value(),
                    99_i64,
                ),
            )
            .await
            .expect("seed unknown-scheme row");
        let err = storage
            .snapshot_versions(&r)
            .await
            .expect_err("unknown scheme token must fail loud");
        assert!(matches!(err, SqliteError::CorruptRow(_)));
    }

    /// Additive-schema proof (acceptance item 3): running `ensure_schema` over
    /// a PRE-EXISTING lane db — one shaped BEFORE `snapshot_versions` existed,
    /// carrying real `nodes` rows — adds the mapping table WITHOUT touching the
    /// existing `nodes` rows (`CREATE TABLE IF NOT EXISTS` is additive, exactly
    /// like the ENRICHMENT_COLUMNS upgrade precedent).
    #[tokio::test]
    async fn ensure_schema_adds_table_to_preexisting_db_without_touching_nodes() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");

        // A pre-existing db: the base `nodes` table with a live row, and NO
        // `snapshot_versions` table.
        storage
            .conn
            .execute_batch(
                r#"
                CREATE TABLE nodes (
                    scope_kind TEXT NOT NULL,
                    artifact_id TEXT NOT NULL,
                    branch TEXT NOT NULL,
                    node_id TEXT NOT NULL,
                    kind TEXT NOT NULL,
                    name TEXT NOT NULL,
                    file_path TEXT,
                    locator_json TEXT,
                    version_start INTEGER NOT NULL,
                    version_end INTEGER,
                    enrichment_json TEXT,
                    content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
                );
                INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start)
                    VALUES ('artifact', 'github.com/me/foo', 'main', 'n1', 'code.Function', 'f', 1);
                "#,
            )
            .await
            .expect("seed pre-existing nodes table");

        // The upgrade.
        storage
            .ensure_schema()
            .await
            .expect("ensure_schema upgrade");

        // The mapping table now exists...
        let mut t = storage
            .conn
            .query(
                "SELECT name FROM sqlite_master WHERE type='table' AND name='snapshot_versions'",
                (),
            )
            .await
            .expect("query sqlite_master");
        assert!(
            t.next().await.expect("row fetch").is_some(),
            "ensure_schema must add snapshot_versions to a pre-existing db"
        );

        // ...and the pre-existing nodes row is untouched.
        let mut c = storage
            .conn
            .query("SELECT count(*) FROM nodes", ())
            .await
            .expect("count nodes");
        let count: i64 = c
            .next()
            .await
            .expect("row fetch")
            .expect("count row")
            .get(0)
            .expect("count column");
        assert_eq!(
            count, 1,
            "the additive schema upgrade must not touch nodes rows"
        );
    }
}
