//! Snapshot↔version mapping — the `snapshot_versions` table (SPEC §3.1.2.2,
//! F4 ruling).
//!
//! Persists the durable link from a committed [`Snapshot`] to the release
//! identity it corresponds to: an optional release `version` (packed release
//! `i64`, `NULL` when the artifact has no release notion — §3.1.2.1), an
//! optional display `label`, and the optional source `git_hash`. Written
//! write-once at ingest (V6) and `hylla_gdd_commit` (V3); read back by the MCP
//! temporal-range resolver (V4) that turns a version/hash range into snapshot
//! bounds. This unit lands the surface + contract lock only — no writer wires
//! it yet.
//!
//! Fail-loud: re-recording an existing `(artifact_id, branch, snapshot)` key is
//! a typed [`LibsqlError::SnapshotVersionConflict`], NEVER a silent overwrite —
//! a wrong version/hash silently replacing the mapping would poison the
//! time-travel deps-context query §3.1.2 names as its consumer. The conflict is
//! detected by the affected-row count of an `ON CONFLICT DO NOTHING` insert,
//! not by string-matching a driver constraint error (the exact
//! substring-error-detection anti-pattern this adapter family exists to kill).

use std::str::FromStr;

use hylla_model::{ArtifactRef, ChangeSetError, NodeError, ReleaseStamp, Snapshot, VersionScheme};
use hylla_storage::SnapshotVersion;

use crate::{LibsqlError, LibsqlStorage};

impl LibsqlStorage {
    /// Records the write-once snapshot↔version mapping row for `r`.
    ///
    /// Uses `INSERT ... ON CONFLICT DO NOTHING` and inspects the affected-row
    /// count rather than parsing a driver constraint-violation string:
    /// `changes() == 0` means the PK already existed ⇒ typed
    /// [`LibsqlError::SnapshotVersionConflict`] with zero writes. The insert is
    /// itself the atomic check-and-write, so no separate read-then-insert TOCTOU
    /// window exists. Nullable `version`/`scheme`/`label`/`git_hash` bind as SQL
    /// `NULL` (never coerced to `0`/`""`).
    ///
    /// NULL-pairing (DL-25) is enforced BY CONSTRUCTION: `version` +
    /// `scheme` are bound from ONE `Option<ReleaseStamp>` — `None` ⇒ both `NULL`,
    /// `Some` ⇒ both non-NULL — so a value-without-scheme (or scheme-without-
    /// value) row cannot be written from this API at all.
    ///
    /// # Errors
    /// [`LibsqlError::SnapshotVersionConflict`] if a row already exists for
    /// `(artifact_id, branch, snapshot)`; [`LibsqlError::Backend`] on a libsql
    /// driver failure.
    pub async fn record_snapshot_version(
        &self,
        r: &ArtifactRef,
        mapping: &SnapshotVersion,
    ) -> Result<(), LibsqlError> {
        // F1 (close-the-class): a durable ArtifactRef-keyed write outside any
        // `ChangeSet::validate` path. An empty-field `r` (pub-field / serde bypass
        // of `ArtifactRef::new`) would mint a phantom mapping row on a `("",
        // branch)` key. Validate the key FIRST through the SAME typed validation
        // path the ChangeSet boundary uses, ZERO writes — never string-matched.
        r.validate().map_err(|e| {
            LibsqlError::Validation(ChangeSetError::Node(NodeError::InvalidScope(e)))
        })?;
        // One Option drives both columns: the pairing is unrepresentable-broken.
        let version = mapping.version.as_ref().map(|s| s.value);
        let scheme = mapping.version.as_ref().map(|s| s.scheme.as_str());
        let affected = self
            .conn
            .execute(
                "INSERT INTO snapshot_versions
                    (artifact_id, branch, snapshot, version, scheme, label, git_hash)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(artifact_id, branch, snapshot) DO NOTHING",
                (
                    r.artifact_id.as_str(),
                    r.branch.as_str(),
                    mapping.snapshot.value(),
                    version,
                    scheme,
                    mapping.label.as_deref(),
                    mapping.git_hash.as_deref(),
                ),
            )
            .await?;
        if affected == 0 {
            return Err(LibsqlError::SnapshotVersionConflict {
                artifact: r.clone(),
                snapshot: mapping.snapshot.value(),
            });
        }
        Ok(())
    }

    /// Reads every [`SnapshotVersion`] mapping row for `r`, ascending by
    /// snapshot (the natural time order the V4 range resolver walks). Nullable
    /// columns hydrate back to `None`, so a `version: None` write round-trips as
    /// `None`, not `Some(0)`. A non-NULL `version` pairs with its `scheme` into
    /// a [`ReleaseStamp`].
    ///
    /// # Errors
    /// - [`LibsqlError::SnapshotVersionSchemeMissing`] (F8) if a row has a
    ///   non-NULL `version` but a NULL `scheme` — a STALE pre-discriminator row
    ///   whose encoding is unknowable; fails LOUD naming re-ingest, NEVER a
    ///   silent scheme default.
    /// - [`LibsqlError::CorruptRow`] if `scheme` holds an unknown token, or if
    ///   `version` is NULL while `scheme` is non-NULL (a pairing this API cannot
    ///   write — a hand-corrupted row).
    /// - [`LibsqlError::Backend`] on a libsql driver failure.
    pub async fn snapshot_versions(
        &self,
        r: &ArtifactRef,
    ) -> Result<Vec<SnapshotVersion>, LibsqlError> {
        let mut rows = self
            .conn
            .query(
                "SELECT snapshot, version, scheme, label, git_hash FROM snapshot_versions
                 WHERE artifact_id = ?1 AND branch = ?2 ORDER BY snapshot ASC",
                (r.artifact_id.as_str(), r.branch.as_str()),
            )
            .await?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await? {
            let snapshot: i64 = row.get(0)?;
            let version: Option<i64> = row.get(1)?;
            let scheme: Option<String> = row.get(2)?;
            let label: Option<String> = row.get(3)?;
            let git_hash: Option<String> = row.get(4)?;
            let version = match (version, scheme) {
                (None, None) => None,
                (Some(value), Some(scheme)) => {
                    let scheme = VersionScheme::from_str(&scheme).map_err(|e| {
                        LibsqlError::CorruptRow(format!(
                            "snapshot_versions row for {r} at snapshot {snapshot}: {e}"
                        ))
                    })?;
                    Some(ReleaseStamp { scheme, value })
                }
                // F8: a version with no scheme is a stale pre-discriminator row.
                (Some(_), None) => {
                    return Err(LibsqlError::SnapshotVersionSchemeMissing {
                        artifact: r.clone(),
                        snapshot,
                    });
                }
                // A scheme with no version is a pairing this API never writes.
                (None, Some(scheme)) => {
                    return Err(LibsqlError::CorruptRow(format!(
                        "snapshot_versions row for {r} at snapshot {snapshot} has scheme \
                         {scheme:?} but a NULL version"
                    )));
                }
            };
            out.push(SnapshotVersion {
                snapshot: Snapshot::new(snapshot),
                version,
                label,
                git_hash,
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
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
    async fn re_record_same_key_is_typed_conflict_no_overwrite() {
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

        let clobber = SnapshotVersion {
            version: Some(ReleaseStamp::semver_bitpack(99)),
            label: Some("WRONG".into()),
            git_hash: Some("f00dcafe".into()),
            ..original.clone()
        };
        let err = storage
            .record_snapshot_version(&r, &clobber)
            .await
            .expect_err("re-recording the same (artifact,branch,snapshot) must conflict");
        assert!(matches!(
            err,
            LibsqlError::SnapshotVersionConflict { artifact, snapshot }
                if artifact == r && snapshot == Snapshot::committed(2).unwrap().value()
        ));

        // Fail-loud never overwrote: the original row is byte-intact.
        let rows = storage.snapshot_versions(&r).await.expect("read back");
        assert_eq!(rows, vec![original]);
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
        let storage = LibsqlStorage::open_in_memory().await.expect("open");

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
    /// typed [`LibsqlError::SnapshotVersionSchemeMissing`] naming re-ingest,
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

        let err = storage
            .snapshot_versions(&r)
            .await
            .expect_err("a version-without-scheme row must fail loud");
        assert!(matches!(
            err,
            LibsqlError::SnapshotVersionSchemeMissing { artifact, snapshot }
                if artifact == r && snapshot == Snapshot::committed(2).unwrap().value()
        ));
    }

    /// A stored `scheme` token that names no known [`VersionScheme`] is a
    /// [`LibsqlError::CorruptRow`], never a silent default — locks the FromStr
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
        assert!(matches!(err, LibsqlError::CorruptRow(_)));
    }

    /// Additive-schema proof (acceptance item 3): running `ensure_schema` over
    /// a PRE-EXISTING lane db — one shaped BEFORE `snapshot_versions` existed,
    /// carrying real `nodes` rows — adds the mapping table WITHOUT touching the
    /// existing `nodes` rows (`CREATE TABLE IF NOT EXISTS` is additive, exactly
    /// like the ENRICHMENT_COLUMNS upgrade precedent).
    #[tokio::test]
    async fn ensure_schema_adds_table_to_preexisting_db_without_touching_nodes() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");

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
