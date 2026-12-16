//! Artifact bookkeeping CRUD — the `artifacts` table.
//!
//! Mirrors [`hylla_storage::Storage`]'s `upsert_artifact`/`get_artifact`/
//! `delete_artifact`/`list_artifacts` quartet. A delete also closes the
//! artifact's open graph and vector rows, so its content stops being current
//! with its bookkeeping row. `get_artifact` returns the
//! typed [`SqliteError::ArtifactNotFound`] rather than a zero-value
//! `ArtifactMeta` — the exact ambiguity the Go MVP's `ArtifactRef` module doc
//! calls out as a repeated bug source (see `hylla_model::artifact` doc
//! comment).

use hylla_model::{ArtifactRef, ChangeSetError, NodeError, Snapshot};
use hylla_storage::{ArtifactMeta, BoardFormat};
use rusqlite::Connection;

use crate::{
    SqliteError, SqliteStorage,
    apply::is_gdd_working_band,
    artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint},
    window::{PerLayout, per_layout},
};

impl SqliteStorage {
    /// Inserts or updates the bookkeeping row for `r`. An existing row (same
    /// `(artifact_id, branch)`) is overwritten in place — this is
    /// bookkeeping metadata, not versioned graph content, so it has no
    /// window-closing history of its own (real history for a re-ingest
    /// lives in the `nodes`/`edges` rows [`crate::apply`] writes).
    ///
    /// # Errors
    /// Returns [`SqliteError::Validation`] (via [`ArtifactRef::validate`]) on an
    /// empty-field `r` — F1 close-the-class: an ArtifactRef-keyed durable write
    /// outside any `ChangeSet::validate` path must reject a phantom key BEFORE any
    /// statement runs (ZERO effect), or [`SqliteError::Backend`] on a SQLite driver
    /// failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn upsert_artifact(
        &self,
        r: &ArtifactRef,
        m: &ArtifactMeta,
    ) -> Result<(), SqliteError> {
        // F1 (close-the-class): a durable ArtifactRef-keyed write outside any
        // `ChangeSet::validate` path — an empty-field `r` would mint a phantom
        // bookkeeping row. Validate the key FIRST through the same typed path,
        // ZERO writes.
        r.validate().map_err(|e| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        let (r, m) = (r.clone(), m.clone());
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                reject_applied_checkpoint(&tx, &r, "upsert_artifact")?;
                tx.execute(
                    "INSERT INTO artifacts
                         (artifact_id, branch, display_name, latest_version, split_label_json,
                          structural_only)
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6)
                         ON CONFLICT(artifact_id, branch) DO UPDATE SET
                             display_name = excluded.display_name,
                             latest_version = excluded.latest_version,
                             split_label_json = excluded.split_label_json,
                             structural_only = excluded.structural_only",
                    (
                        r.artifact_id.as_str(),
                        r.branch.as_str(),
                        m.display_name.as_str(),
                        m.latest_version.value(),
                        crate::reads::split_label_json(m.split_label.as_ref())?,
                        i64::from(m.structural_only),
                    ),
                )?;
                bump_mutation_epoch(&tx, &r)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Atomically raises `r`'s `latest_version` to `max(existing, candidate)` in
    /// ONE statement, PRESERVING an existing `display_name` (AF7(i)) — the
    /// lost-update-free replacement for the retraction/ingest band-advance's
    /// `get_artifact`-check-then-`upsert_artifact` race, where two concurrent
    /// structural writers both read the same head and the LOWER write lands last,
    /// silently regressing `latest_version`.
    ///
    /// The `INSERT` seeds a fresh row at `candidate` with `artifact_id` as the
    /// provisional `display_name` (a retraction may precede any structural
    /// ingest); `ON CONFLICT` takes the candidate ONLY when its committed BAND is
    /// strictly greater than the stored head's band — BAND-aware, not a raw-value
    /// `MAX` (F-D1 M1). The raw `MAX(latest_version, excluded)` this replaced
    /// DIVERGED from the trait-default/port-double band compare: a working-band
    /// candidate (`3_000_007`) raw-exceeds a committed head (`3_000_000`) and the
    /// old upsert ADVANCED to it, while a band compare no-oped — so the two
    /// backends disagreed. Band division (`/ SCALE`, matching [`Snapshot::band`]'s
    /// truncating divide for non-negatives) makes them agree, and the write stays
    /// monotonic under concurrency — a lower-or-equal band candidate is a no-op,
    /// never a regress. Returns the CURRENT stored meta (a concurrent higher
    /// advance may already have won; still a truthful head).
    ///
    /// A working-band `candidate` (`>= SCALE`, off a committed boundary) is
    /// rejected LOUD BEFORE any write — a head advance records committed identity
    /// only (a working-band value is exactly the residue `reconcile_working_band`
    /// sweeps), and the reject is symmetric with the port double so neither
    /// backend can create it.
    ///
    /// # Errors
    /// Returns [`SqliteError::Validation`] (via [`ArtifactRef::validate`]) on an
    /// empty-field `r`, or [`SqliteError::ArtifactAdvanceWorkingBand`] on a
    /// working-band candidate; both are rejected before dispatching a statement and
    /// therefore have ZERO write effect. Once the `INSERT ... RETURNING` statement
    /// is dispatched, a [`SqliteError::Backend`] can leave the write outcome
    /// indeterminate. [`SqliteError::CorruptRow`] reports the impossible case where
    /// the single-row `RETURNING` statement yields zero or any count other than one
    /// after its cursor is fully drained.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn advance_artifact_latest_version(
        &self,
        r: &ArtifactRef,
        candidate: Snapshot,
    ) -> Result<ArtifactMeta, SqliteError> {
        // F1 (close-the-class): a durable ArtifactRef-keyed write outside any
        // `ChangeSet::validate` path — an empty-field `r` would SEED a phantom
        // bookkeeping row. Validate the key FIRST (before the working-band guard),
        // ZERO writes.
        r.validate().map_err(|e| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        if is_gdd_working_band(candidate) {
            return Err(SqliteError::ArtifactAdvanceWorkingBand {
                candidate: candidate.value(),
            });
        }
        let r = r.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let r = &r;
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                reject_applied_checkpoint(&tx, r, "advance_artifact_latest_version")?;
                let mut stmt = tx.prepare(
                    "INSERT INTO artifacts (artifact_id, branch, display_name, latest_version)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(artifact_id, branch) DO UPDATE SET
                     latest_version = CASE
                         WHEN excluded.latest_version / ?5 > latest_version / ?5
                         THEN excluded.latest_version
                         ELSE latest_version
                     END
                 RETURNING display_name, latest_version, split_label_json, structural_only",
                )?;
                let mut rows = stmt.query((
                    r.artifact_id.as_str(),
                    r.branch.as_str(),
                    r.artifact_id.as_str(),
                    candidate.value(),
                    Snapshot::SCALE,
                ))?;
                let row = rows.next()?.ok_or_else(|| {
                    SqliteError::CorruptRow(
                        "advance_artifact_latest_version RETURNING yielded no row".to_owned(),
                    )
                })?;
                let display_name: String = row.get(0)?;
                let latest_version: i64 = row.get(1)?;
                let split_label = crate::reads::split_label_from(row.get(2)?)?;
                let structural_only = crate::reads::structural_only_from(row.get(3)?)?;
                let mut row_count = 1_u64;
                while rows.next()?.is_some() {
                    row_count += 1;
                }
                if row_count != 1 {
                    return Err(SqliteError::CorruptRow(format!(
                        "advance_artifact_latest_version RETURNING yielded {row_count} rows"
                    )));
                }
                let meta = ArtifactMeta {
                    display_name,
                    latest_version: Snapshot::new(latest_version),
                    split_label,
                    structural_only,
                };
                drop(rows);
                drop(stmt);
                bump_mutation_epoch(&tx, r)?;
                tx.commit()?;
                Ok(meta)
            })
            .await
    }

    /// Reads the bookkeeping row for `r`.
    ///
    /// # Errors
    /// Returns [`SqliteError::ArtifactNotFound`] if no row exists for `r` —
    /// never a silently-returned zero-value `ArtifactMeta` (identity-triple
    /// round-trip contract).
    pub async fn get_artifact(&self, r: &ArtifactRef) -> Result<ArtifactMeta, SqliteError> {
        let r = r.clone();
        self.conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT display_name, latest_version, split_label_json, structural_only
                 FROM artifacts
                 WHERE artifact_id = ?1 AND branch = ?2",
                )?;
                let mut rows = stmt.query((r.artifact_id.as_str(), r.branch.as_str()))?;

                match rows.next()? {
                    Some(row) => {
                        let display_name: String = row.get(0)?;
                        let latest_version: i64 = row.get(1)?;
                        Ok(ArtifactMeta {
                            display_name,
                            latest_version: Snapshot::new(latest_version),
                            split_label: crate::reads::split_label_from(row.get(2)?)?,
                            structural_only: crate::reads::structural_only_from(row.get(3)?)?,
                        })
                    }
                    None => Err(SqliteError::ArtifactNotFound(r.clone())),
                }
            })
            .await
    }

    /// Deletes the bookkeeping row for `r`, if any, and closes every open
    /// node, edge and vector row of `r` in the same transaction. Idempotent —
    /// deleting a key that was never inserted (or already deleted) is not an
    /// error, matching ordinary SQL `DELETE` semantics.
    ///
    /// The rows are closed, not erased: each window ends at the committed
    /// snapshot after the newest one `r`'s rows, head or mappings name, so a
    /// read at an earlier snapshot still finds them and no read from that
    /// snapshot on does. A store with no vector table closes nodes and edges
    /// alone.
    ///
    /// # Errors
    /// Returns [`SqliteError::Validation`] (via [`ArtifactRef::validate`]) on an
    /// empty-field `r` — F1 close-the-class: an ArtifactRef-keyed durable write
    /// outside any `ChangeSet::validate` path must reject a phantom key BEFORE any
    /// statement runs (ZERO effect), or [`SqliteError::Backend`] on a SQLite driver
    /// failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    /// [`SqliteError::Snapshot`] when no committed snapshot is left after the
    /// newest one `r` names; the transaction rolls back.
    /// [`SqliteError::CasDrift`] with cause [`hylla_storage::CasDriftCause::WorkingBandClobber`]
    /// if a node or edge carries a working stamp on either end; nothing is written.
    pub async fn delete_artifact(&self, r: &ArtifactRef) -> Result<(), SqliteError> {
        r.validate().map_err(|e| {
            SqliteError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        let r = r.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let r = &r;
                let (tx, format) = crate::schema::begin_checked_write(conn, role)?;
                reject_applied_checkpoint(&tx, r, "delete_artifact")?;
                close_open_content(&tx, format, r)?;
                tx.execute(
                    "DELETE FROM artifacts WHERE artifact_id = ?1 AND branch = ?2",
                    (r.artifact_id.as_str(), r.branch.as_str()),
                )?;
                bump_mutation_epoch(&tx, r)?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Lists every tracked artifact with its metadata in one call.
    ///
    /// # Errors
    /// Returns [`SqliteError::Backend`] on a SQLite driver failure, or
    /// [`SqliteError::CorruptRow`] if a stored `(artifact_id, branch)` pair
    /// can no longer construct a valid [`ArtifactRef`] (both fields are
    /// `NOT NULL` at the schema level, so this only fires if the row was
    /// written by something other than `upsert_artifact`).
    pub async fn list_artifacts(&self) -> Result<Vec<(ArtifactRef, ArtifactMeta)>, SqliteError> {
        self.conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT artifact_id, branch, display_name, latest_version, split_label_json,
                        structural_only
                 FROM artifacts",
                )?;
                let mut rows = stmt.query(())?;

                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    let artifact_id: String = row.get(0)?;
                    let branch: String = row.get(1)?;
                    let display_name: String = row.get(2)?;
                    let latest_version: i64 = row.get(3)?;
                    let split_label = crate::reads::split_label_from(row.get(4)?)?;
                    let structural_only = crate::reads::structural_only_from(row.get(5)?)?;

                    let r = ArtifactRef::new(artifact_id, branch)
                        .map_err(|e| SqliteError::CorruptRow(e.to_string()))?;
                    out.push((
                        r,
                        ArtifactMeta {
                            display_name,
                            latest_version: Snapshot::new(latest_version),
                            split_label,
                            structural_only,
                        },
                    ));
                }
                Ok(out)
            })
            .await
    }
}

/// The newest snapshot `r`'s head or its version mappings name.
const NEWEST_RECORDED_SQL: &str = "SELECT MAX(
         COALESCE((SELECT latest_version FROM artifacts
                    WHERE artifact_id = ?1 AND branch = ?2), 0),
         COALESCE((SELECT MAX(snapshot) FROM snapshot_versions
                    WHERE artifact_id = ?1 AND branch = ?2), 0))";

/// The newest snapshot any vector row of `r` opened or closed at. An end
/// that is the open end names no snapshot.
const NEWEST_VECTOR_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT MAX(
         COALESCE((SELECT MAX(snapshot_start) FROM node_embeddings
                    WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2), 0),
         COALESCE((SELECT MAX(snapshot_end) FROM node_embeddings
                    WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
                      AND ",
    w::not_open_end!(),
    "), 0))"
));

/// A working stamp on either end belongs to the edit session, including a
/// working close with no successor. Never close the artifact past that edit.
fn reject_working_delete(
    tx: &Connection,
    format: BoardFormat,
    key: (&str, &str),
) -> Result<(), SqliteError> {
    use hylla_storage::{ClobberRemedy, WindowBound};

    let layout = crate::schema::layout_of(format);
    for (table, id) in [("nodes", "node_id"), ("edges", "from_id")] {
        let sql = format!(
            "SELECT {id}, snapshot_start, snapshot_end FROM {table}
             WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2
               AND ((snapshot_start >= ?3 AND snapshot_start % ?3 != 0)
                 OR ({closed_end} AND snapshot_end >= ?3 AND snapshot_end % ?3 != 0))
             LIMIT 1",
            closed_end = crate::window::in_layout!(layout, |w| concat!(
                w::closed!(),
                " AND ",
                w::not_open_end!()
            )),
        );
        let mut stmt = tx.prepare(&sql)?;
        let mut rows = stmt.query((key.0, key.1, Snapshot::SCALE))?;
        if let Some(row) = rows.next()? {
            let id: String = row.get(0)?;
            let start: i64 = row.get(1)?;
            let (stamp, bound) = if is_gdd_working_band(Snapshot::new(start)) {
                (start, WindowBound::Start)
            } else {
                (row.get(2)?, WindowBound::End)
            };
            crate::apply::reject_working_clobber(
                &id,
                stamp,
                bound,
                "artifact deletion",
                ClobberRemedy::Ingest,
            )?;
        }
    }
    Ok(())
}

/// Closes every open node, edge and vector row of `r` at the committed
/// snapshot after the newest one its rows, its head or its mappings name, so
/// every closed window ends after it starts and after every snapshot a reader
/// could have pinned. Other scopes keep their own snapshot histories.
fn close_open_content(
    tx: &Connection,
    format: BoardFormat,
    r: &ArtifactRef,
) -> Result<(), SqliteError> {
    let layout = crate::schema::layout_of(format);
    let key = (r.artifact_id.as_str(), r.branch.as_str());
    reject_working_delete(tx, format, key)?;
    let rows = crate::reads::scope_high_water(tx, "artifact", key.0, key.1, format, None)?;
    let recorded: i64 = tx.query_row(NEWEST_RECORDED_SQL, key, |row| row.get(0))?;
    let vectors = crate::vector::node_embeddings_table_present(tx)?;
    let vector_rows: i64 = if vectors {
        tx.query_row(NEWEST_VECTOR_SQL.get(layout), key, |row| row.get(0))?
    } else {
        0
    };
    let newest = rows.value().max(recorded).max(vector_rows);
    let close_at = Snapshot::new(newest).next_committed()?.value();
    let bound = (close_at, key.0, key.1);
    tx.execute(
        crate::node_rows::CLOSE_OPEN_OF_ARTIFACT_SQL.get(layout),
        bound,
    )?;
    tx.execute(
        crate::edge_rows::CLOSE_OPEN_OF_ARTIFACT_SQL.get(layout),
        bound,
    )?;
    if vectors {
        tx.execute(
            crate::embedding_rows::CLOSE_OPEN_OF_ARTIFACT_SQL.get(layout),
            bound,
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use futures::TryStreamExt;
    use hylla_model::{EdgeQuery, NodeIdBuilder, NodeQuery, Scope, SnapshotPredicate};
    use hylla_test_support::fixtures::{make_changeset, make_node};
    use hylla_test_support::rows::{
        EdgeRow, EmbeddingRow, NodeRow, ScopeKey, Window, embedding_le_bytes, end_from_stored,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    fn meta(name: &str, version: i64) -> ArtifactMeta {
        ArtifactMeta {
            display_name: name.to_string(),
            latest_version: Snapshot::new(version),
            split_label: None,
            structural_only: false,
        }
    }

    #[tokio::test]
    async fn get_artifact_on_missing_row_returns_typed_not_found() {
        let storage = store().await;
        let err = storage.get_artifact(&artifact()).await.unwrap_err();
        assert!(matches!(err, SqliteError::ArtifactNotFound(r) if r == artifact()));
    }

    #[tokio::test]
    async fn upsert_then_get_round_trips() {
        let storage = store().await;
        storage
            .upsert_artifact(&artifact(), &meta("foo", 3))
            .await
            .expect("upsert");

        let got = storage.get_artifact(&artifact()).await.expect("get");
        assert_eq!(got, meta("foo", 3));
    }

    #[tokio::test]
    async fn upsert_twice_overwrites_in_place() {
        let storage = store().await;
        storage
            .upsert_artifact(&artifact(), &meta("foo", 1))
            .await
            .unwrap();
        storage
            .upsert_artifact(&artifact(), &meta("foo-renamed", 2))
            .await
            .unwrap();

        let got = storage.get_artifact(&artifact()).await.unwrap();
        assert_eq!(got, meta("foo-renamed", 2));

        // Only one row survives — this table is bookkeeping, not history.
        let all = storage.list_artifacts().await.unwrap();
        assert_eq!(all.len(), 1);
    }

    #[tokio::test]
    async fn delete_artifact_is_idempotent() {
        let storage = store().await;
        storage
            .delete_artifact(&artifact())
            .await
            .expect("delete missing is ok");

        storage
            .upsert_artifact(&artifact(), &meta("foo", 1))
            .await
            .unwrap();
        storage
            .delete_artifact(&artifact())
            .await
            .expect("delete existing");
        assert!(storage.get_artifact(&artifact()).await.is_err());

        // Deleting again is still not an error.
        storage
            .delete_artifact(&artifact())
            .await
            .expect("delete again");
    }

    /// AF7(i): the atomic advance is MONOTONIC and lost-update-free. A lower
    /// candidate never regresses the head, a higher one advances it, a fresh
    /// artifact is seeded, and `display_name` is preserved across advances —
    /// exactly the guarantees a concurrent structural ingest's band-advance needs
    /// that the old `get`-check-`upsert` idiom could not give.
    #[tokio::test]
    async fn advance_latest_version_is_monotonic_and_preserves_display_name() {
        let storage = store().await;
        let a = artifact();

        // Fresh artifact: seeded at the candidate (display_name = artifact_id).
        let seeded = storage
            .advance_artifact_latest_version(&a, Snapshot::committed(3).unwrap())
            .await
            .expect("seed advance");
        assert_eq!(seeded.latest_version, Snapshot::committed(3).unwrap());
        assert_eq!(seeded.display_name, a.artifact_id.as_str());
        assert_eq!(
            seeded,
            storage.get_artifact(&a).await.expect("seeded later get"),
            "the returned meta must equal the stored row"
        );

        // Give it a real display_name via the normal upsert path.
        storage
            .upsert_artifact(&a, &meta("Foo", Snapshot::committed(3).unwrap().value()))
            .await
            .unwrap();

        // Discard a same-candidate success, then retry it: the retry returns the
        // same current meta/name, not a stale or fabricated value.
        storage
            .advance_artifact_latest_version(&a, Snapshot::committed(3).unwrap())
            .await
            .expect("discarded same-candidate success");
        let retried = storage
            .advance_artifact_latest_version(&a, Snapshot::committed(3).unwrap())
            .await
            .expect("same-candidate retry");
        assert_eq!(
            retried,
            meta("Foo", Snapshot::committed(3).unwrap().value()),
            "same-candidate retry returns the current meta/name"
        );
        assert_eq!(retried, storage.get_artifact(&a).await.expect("retry get"));

        // A LOWER candidate is a no-op: head stays at 3, name preserved.
        let regressed = storage
            .advance_artifact_latest_version(&a, Snapshot::committed(1).unwrap())
            .await
            .expect("lower advance");
        assert_eq!(
            regressed.latest_version,
            Snapshot::committed(3).unwrap(),
            "a lower candidate must never regress the head"
        );
        assert_eq!(regressed.display_name, "Foo", "display_name preserved");

        // A HIGHER candidate advances, still preserving the name.
        let advanced = storage
            .advance_artifact_latest_version(&a, Snapshot::committed(7).unwrap())
            .await
            .expect("higher advance");
        assert_eq!(advanced.latest_version, Snapshot::committed(7).unwrap());
        assert_eq!(advanced.display_name, "Foo");

        let lower_retry = storage
            .advance_artifact_latest_version(&a, Snapshot::committed(1).unwrap())
            .await
            .expect("lower retry after higher");
        assert_eq!(
            lower_retry, advanced,
            "retrying lower after a higher head must return the higher current meta"
        );
    }

    /// AF7(i) concurrency lock (F-D1-2 item 4): `advance_artifact_latest_version`
    /// is atomic AND band-monotonic under REAL concurrent contention. `N` tasks
    /// race mixed committed bands against one shared SQLite connection; every
    /// advance succeeds (zero errors) and the final head converges on the MAX
    /// band — never a lost update where a LOWER writer landing last regresses the
    /// head. The single atomic `INSERT ... ON CONFLICT` band-`CASE` is what makes
    /// this hold; the `get`-check-`upsert` idiom this replaced could not, and the
    /// serial monotonic test above cannot discriminate the race.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn advance_latest_version_is_atomic_under_concurrent_band_race() {
        use tokio::task::JoinSet;

        let storage = store().await;
        let a = artifact();

        // A deterministic mixed-band permutation of `1..=N` (no rand dep): a
        // stride-7 walk mod N (gcd(7,32)=1) visits every band exactly once, so
        // bands arrive SHUFFLED, not monotonically — a lost-update bug surfaces as
        // a final head below N.
        const N: i64 = 32;
        let bands: Vec<i64> = (0..N).map(|i| ((i * 7) % N) + 1).collect();

        let mut set = JoinSet::new();
        for band in bands {
            let storage = storage.clone();
            let a = a.clone();
            set.spawn(async move {
                let candidate = Snapshot::committed(band).unwrap();
                let result = storage.advance_artifact_latest_version(&a, candidate).await;
                (candidate, result)
            });
        }

        while let Some(joined) = set.join_next().await {
            let (candidate, returned) = joined.expect("advance task must not panic");
            let returned = returned.expect("every concurrent advance must succeed (zero errors)");
            assert!(
                returned.latest_version.band() >= candidate.band(),
                "each concurrent return must be at least its own candidate band"
            );
        }

        let head = storage.get_artifact(&a).await.expect("final head");
        assert_eq!(
            head.latest_version,
            Snapshot::committed(N).unwrap(),
            "concurrent mixed-band advances must converge on the MAX band, never a lost update"
        );
    }

    /// Independent on-disk handles must observe the same monotonic head across
    /// concurrent advances, fresh readers, and a close/reopen durability boundary.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn advance_latest_version_is_durable_across_independent_local_handles() {
        use std::sync::Arc;

        use tokio::sync::Barrier;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("artifact-advance.db");
        let first_handle = SqliteStorage::open_local_waiting(&path).await;
        let second_handle = SqliteStorage::open_local_waiting(&path).await;
        first_handle.ensure_schema().await.expect("first schema");
        second_handle.ensure_schema().await.expect("second schema");
        let a = artifact();
        let lower = Snapshot::committed(3).expect("lower committed candidate");
        let higher = Snapshot::committed(7).expect("higher committed candidate");
        let barrier = Arc::new(Barrier::new(2));

        let first_barrier = barrier.clone();
        let second_barrier = barrier.clone();
        let (first_result, second_result) = tokio::join!(
            async {
                first_barrier.wait().await;
                first_handle
                    .advance_artifact_latest_version(&a, lower)
                    .await
            },
            async {
                second_barrier.wait().await;
                second_handle
                    .advance_artifact_latest_version(&a, higher)
                    .await
            }
        );
        for (candidate, returned) in [(lower, first_result), (higher, second_result)] {
            let returned = returned.expect("independent handle advance");
            assert!(
                returned.latest_version.band() >= candidate.band(),
                "each returned head must be at least its own candidate band"
            );
        }

        first_handle
            .advance_artifact_latest_version(&a, higher)
            .await
            .expect("discarded same-candidate success");
        let retry = second_handle
            .advance_artifact_latest_version(&a, higher)
            .await
            .expect("same-candidate retry through the other handle");
        assert!(
            retry.latest_version.band() >= higher.band(),
            "retry returns the current or a higher head"
        );
        assert_eq!(retry.display_name, a.artifact_id.as_str());

        let fresh_reader = SqliteStorage::open_local(&path)
            .await
            .expect("open fresh reader");
        fresh_reader
            .ensure_schema()
            .await
            .expect("fresh reader schema");
        let final_meta = fresh_reader
            .get_artifact(&a)
            .await
            .expect("fresh final read");
        assert_eq!(
            final_meta, retry,
            "fresh handle sees the retry's current meta"
        );
        assert_eq!(
            final_meta.latest_version, higher,
            "fresh handle sees max band"
        );

        drop(fresh_reader);
        drop(first_handle);
        drop(second_handle);

        let reopened = SqliteStorage::open_local(&path)
            .await
            .expect("reopen after close");
        reopened.ensure_schema().await.expect("reopened schema");
        assert_eq!(
            reopened.get_artifact(&a).await.expect("durable final read"),
            final_meta,
            "max head and metadata survive closing every prior handle"
        );
    }

    /// A store whose file holds the vector table.
    async fn vector_store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(std::num::NonZeroU32::new(8).expect("non-zero"))
            .expect("configure vector dim");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    /// Two open nodes of `r`, the edge between them and, with `vectors`, the
    /// first node's open vector, all opening at `at`.
    async fn seed_content(storage: &SqliteStorage, r: &ArtifactRef, at: Snapshot, vectors: bool) {
        let r = r.clone();
        storage
            .conn
            .with_conn(move |conn| {
                let scope = ScopeKey::artifact(r.artifact_id.as_str(), r.branch.as_str());
                let id = |segment: &str| {
                    NodeIdBuilder::new(&r)
                        .segment(segment)
                        .build()
                        .as_str()
                        .to_owned()
                };
                let open = Window::open(at.value());
                for segment in ["thing", "dep"] {
                    NodeRow::new(scope, &id(segment), open).insert(conn)?;
                }
                EdgeRow::new(
                    scope,
                    &id("thing"),
                    &id("dep"),
                    "depends_on",
                    "imports",
                    open,
                )
                .insert(conn)?;
                if vectors {
                    let bytes = embedding_le_bytes(&[1.0; 8]);
                    EmbeddingRow::new(scope, &id("thing"), "content", bytes, open).insert(conn)?;
                }
                Ok(())
            })
            .await
            .expect("seed content");
    }

    /// Each distinct window end of `r`'s rows in `table`; `None` is open.
    async fn row_ends(
        storage: &SqliteStorage,
        table: &'static str,
        r: &ArtifactRef,
    ) -> BTreeSet<Option<i64>> {
        let r = r.clone();
        storage
            .conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(&format!(
                    "SELECT snapshot_end FROM {table}
                     WHERE scope_kind = 'artifact' AND artifact_id = ?1 AND branch = ?2"
                ))?;
                let mut rows = stmt.query((r.artifact_id.as_str(), r.branch.as_str()))?;
                let mut ends = BTreeSet::new();
                while let Some(row) = rows.next()? {
                    ends.insert(end_from_stored(row.get(0)?));
                }
                Ok(ends)
            })
            .await
            .expect("row ends")
    }

    async fn has_vector_table(storage: &SqliteStorage) -> bool {
        storage
            .conn
            .with_read(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'node_embeddings'",
                )?;
                Ok(stmt.exists(())?)
            })
            .await
            .expect("table probe")
    }

    /// How many nodes and edges of `r` a read at `at` returns.
    async fn read_at(storage: &SqliteStorage, r: &ArtifactRef, at: Snapshot) -> (usize, usize) {
        let scope = Some(Scope::Artifact(r.clone()));
        let snapshot = Some(SnapshotPredicate::At(at));
        let nodes: Vec<_> = storage
            .nodes(NodeQuery {
                scope: scope.clone(),
                snapshot,
                ..NodeQuery::default()
            })
            .try_collect()
            .await
            .expect("node read");
        let edges: Vec<_> = storage
            .edges(EdgeQuery {
                scope,
                snapshot,
                ..EdgeQuery::default()
            })
            .try_collect()
            .await
            .expect("edge read");
        (nodes.len(), edges.len())
    }

    /// A delete closes the artifact branch's open nodes, edges and vectors at
    /// the committed snapshot after its head: none of them reads as current
    /// after it, a read at an earlier snapshot still finds each, and another
    /// artifact or the same artifact on another branch keeps its rows open.
    /// A store with no vector table deletes the same way.
    #[tokio::test]
    async fn delete_artifact_closes_its_open_content_and_keeps_its_history() {
        let opened = Snapshot::committed(1).unwrap();
        let head = Snapshot::committed(2).unwrap();
        let closed = Snapshot::committed(3).unwrap();
        for (case, vectors) in [("with vectors", true), ("without vectors", false)] {
            let storage = if vectors {
                vector_store().await
            } else {
                store().await
            };
            assert_eq!(has_vector_table(&storage).await, vectors, "{case}");
            let deleted = artifact();
            let other_artifact = ArtifactRef::new("github.com/me/bar", "main").unwrap();
            let other_branch = ArtifactRef::new("github.com/me/foo", "dev").unwrap();
            for r in [&deleted, &other_artifact, &other_branch] {
                seed_content(&storage, r, opened, vectors).await;
                storage
                    .upsert_artifact(r, &meta("x", head.value()))
                    .await
                    .unwrap();
            }

            storage.delete_artifact(&deleted).await.expect("delete");

            let tables: &[&'static str] = if vectors {
                &["nodes", "edges", "node_embeddings"]
            } else {
                &["nodes", "edges"]
            };
            for &table in tables {
                assert_eq!(
                    row_ends(&storage, table, &deleted).await,
                    BTreeSet::from([Some(closed.value())]),
                    "{case}: every {table} row of the deleted artifact is closed after its head"
                );
                for kept in [&other_artifact, &other_branch] {
                    assert_eq!(
                        row_ends(&storage, table, kept).await,
                        BTreeSet::from([None]),
                        "{case}: {table} of {kept} stays open"
                    );
                }
            }
            for (at, seen) in [(opened, (2, 1)), (head, (2, 1)), (closed, (0, 0))] {
                assert_eq!(
                    read_at(&storage, &deleted, at).await,
                    seen,
                    "{case}: nodes and edges read at {at:?}"
                );
            }

            storage
                .delete_artifact(&deleted)
                .await
                .expect("delete again");
            for &table in tables {
                assert_eq!(
                    row_ends(&storage, table, &deleted).await,
                    BTreeSet::from([Some(closed.value())]),
                    "{case}: a second delete moves no {table} close"
                );
            }
        }
    }

    #[tokio::test]
    async fn delete_artifact_refuses_live_working_content_without_writes() {
        let r = artifact();
        let head = Snapshot::committed(1).unwrap();
        let working = Snapshot::working(1, 1).unwrap();
        let original = meta("edited", head.value());
        for (case, window, at, live) in [
            (
                "working start",
                Window::open(working.value()),
                working,
                true,
            ),
            (
                "working close",
                Window::closed(head.value(), working.value()),
                head,
                true,
            ),
            (
                "numeric open end",
                Window::closed(head.value(), hylla_model::axes::OPEN),
                head,
                false,
            ),
        ] {
            let storage = store().await;
            storage.upsert_artifact(&r, &original).await.unwrap();
            let key = r.clone();
            storage
                .conn
                .with_conn(move |conn| {
                    let scope = ScopeKey::artifact(key.artifact_id.as_str(), key.branch.as_str());
                    let id = NodeIdBuilder::new(&key).segment("edited").build();
                    NodeRow::new(scope, id.as_str(), window).insert(conn)?;
                    Ok(())
                })
                .await
                .unwrap();
            if live {
                let before = storage.working_band_state(&r).await.unwrap().unwrap();
                assert_eq!(read_at(&storage, &r, at).await, (1, 0), "{case}");
                let result = storage.delete_artifact(&r).await;
                assert!(
                    matches!(
                        result,
                        Err(SqliteError::CasDrift {
                            cause: hylla_storage::CasDriftCause::WorkingBandClobber { .. },
                            ..
                        })
                    ),
                    "{case}: {result:?}"
                );
                assert_eq!(storage.get_artifact(&r).await.unwrap(), original, "{case}");
                assert_eq!(read_at(&storage, &r, at).await, (1, 0), "{case}");
                assert_eq!(
                    storage.working_band_state(&r).await.unwrap(),
                    Some(before),
                    "{case}"
                );
                storage
                    .reconcile_working_band(&r, head.band())
                    .await
                    .unwrap();
            }
            assert_eq!(
                storage.working_band_state(&r).await.unwrap(),
                None,
                "{case}"
            );
            storage.delete_artifact(&r).await.unwrap();
            assert!(
                matches!(
                    storage.get_artifact(&r).await,
                    Err(SqliteError::ArtifactNotFound(_))
                ),
                "{case}"
            );
        }
    }

    /// Deleting an artifact must not write to another scope's snapshot history.
    #[tokio::test]
    async fn delete_artifact_leaves_edges_owned_by_other_scopes_open() {
        let storage = store().await;
        let opened = Snapshot::committed(1).unwrap();
        let head = Snapshot::committed(2).unwrap();
        let deleted = artifact();
        let other = ArtifactRef::new("github.com/me/bar", "main").unwrap();
        for r in [&deleted, &other] {
            seed_content(&storage, r, opened, false).await;
            storage
                .upsert_artifact(r, &meta("x", head.value()))
                .await
                .unwrap();
        }
        let id = |r: &ArtifactRef, segment: &str| {
            NodeIdBuilder::new(r)
                .segment(segment)
                .build()
                .as_str()
                .to_owned()
        };
        let concept = id(&hylla_model::corpus_concept_namespace(), "idea");
        let other_scope = || {
            (
                "artifact",
                other.artifact_id.to_string(),
                other.branch.to_string(),
            )
        };
        let corpus = || ("corpus", String::new(), String::new());
        let seeded = [
            (other_scope(), id(&other, "thing"), id(&deleted, "thing")),
            (other_scope(), id(&deleted, "dep"), id(&other, "dep")),
            (corpus(), concept.clone(), id(&deleted, "thing")),
            (corpus(), id(&deleted, "dep"), concept.clone()),
            (corpus(), concept.clone(), id(&other, "thing")),
        ];
        storage
            .conn
            .with_conn(move |conn| {
                NodeRow::new(ScopeKey::corpus(), &concept, Window::open(opened.value()))
                    .insert(conn)?;
                for (scope, from, to) in &seeded {
                    let key = if scope.0 == "corpus" {
                        ScopeKey::corpus()
                    } else {
                        ScopeKey::artifact(&scope.1, &scope.2)
                    };
                    EdgeRow::new(
                        key,
                        from,
                        to,
                        "depends_on",
                        "imports",
                        Window::open(opened.value()),
                    )
                    .insert(conn)?;
                }
                Ok(())
            })
            .await
            .expect("seed cross-scope edges");

        storage.delete_artifact(&deleted).await.expect("delete");

        let edges_at = |scope: Scope, at: Snapshot| {
            let storage = &storage;
            async move {
                let edges: Vec<_> = storage
                    .edges(EdgeQuery {
                        scope: Some(scope),
                        snapshot: Some(SnapshotPredicate::At(at)),
                        ..EdgeQuery::default()
                    })
                    .try_collect()
                    .await
                    .expect("edge read");
                edges.len()
            }
        };
        for (case, scope, at, seen) in [
            (
                "other artifact at its head",
                Scope::Artifact(other.clone()),
                head,
                3,
            ),
            (
                "other artifact at its next band",
                Scope::Artifact(other.clone()),
                Snapshot::committed(3).unwrap(),
                3,
            ),
            ("corpus at the first band", Scope::Corpus, opened, 3),
            ("corpus at the next band", Scope::Corpus, head, 3),
        ] {
            assert_eq!(edges_at(scope, at).await, seen, "{case}");
        }
    }

    /// With no published head, ingest proposes band one again. The closed
    /// history still occupies it, so the candidate cannot be published.
    #[tokio::test]
    async fn reingest_after_delete_refuses_the_first_band_and_keeps_history() {
        let storage = store().await;
        let r = artifact();
        let opened = Snapshot::committed(1).unwrap();
        let again = Snapshot::committed(1).unwrap();
        seed_content(&storage, &r, opened, false).await;
        storage
            .upsert_artifact(&r, &meta("foo", opened.value()))
            .await
            .unwrap();
        storage.delete_artifact(&r).await.expect("delete");

        let error = storage
            .apply_ingest_candidate(hylla_storage::IngestCandidateApply {
                artifact: r.clone(),
                expected_base: None,
                expected_mutation_epoch: storage.artifact_mutation_epoch(&r).await.unwrap(),
                candidate: again,
                publication_mapping: None,
                request_digest: hylla_storage::IngestDigest::new("a".repeat(64)).unwrap(),
                write_digest: hylla_storage::IngestDigest::new("b".repeat(64)).unwrap(),
                changes: make_changeset(
                    Scope::Artifact(r.clone()),
                    vec![make_node(&r, "thing", again.value())],
                ),
                embeddings: vec![],
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                receipt_seed: vec![1],
            })
            .await
            .expect_err("band one still holds the deleted artifact's history");

        let closed = Snapshot::committed(2).unwrap();
        assert!(matches!(error, SqliteError::IngestUnpublishedStateDrift {
            artifact, expected_head: None, actual_max
        } if artifact == r && actual_max == closed.value()));
        assert_eq!(
            read_at(&storage, &r, closed).await,
            (0, 0),
            "no new content"
        );
        assert_eq!(read_at(&storage, &r, opened).await, (2, 1), "history");
    }

    #[tokio::test]
    async fn list_artifacts_returns_every_tracked_artifact() {
        let storage = store().await;
        let a = ArtifactRef::new("github.com/me/a", "main").unwrap();
        let b = ArtifactRef::new("github.com/me/b", "main").unwrap();
        storage.upsert_artifact(&a, &meta("a", 1)).await.unwrap();
        storage.upsert_artifact(&b, &meta("b", 1)).await.unwrap();

        let mut all = storage.list_artifacts().await.unwrap();
        all.sort_by(|x, y| x.0.artifact_id.cmp(&y.0.artifact_id));
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].0, a);
        assert_eq!(all[1].0, b);
    }
}
