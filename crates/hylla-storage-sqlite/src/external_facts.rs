//! External-fact + DOI-binding side-store — the `external_facts` and
//! `doi_nodes` tables.
//!
//! Backs `veracity` WITHOUT touching the graph. `veracity` is a poisoning-
//! defended weight: it may only ever be set from an
//! external, source-attributed, DOI-keyed fact. This module persists that
//! evidence (`external_facts`, append-only) and the DOI↔node join
//! (`doi_nodes`) the Wt2c2 matching pass walks to decide which node's veracity
//! a fact grounds. Both tables live OUTSIDE [`crate::apply`]/`ChangeSet` (the
//! ONLY `nodes`/`edges` write unit) — a fact fetch or a `--doi` bind mints no
//! graph snapshot, exactly like the non-versioned activation side-table.
//!
//! Append-only vs idempotent, on purpose:
//! - `external_facts` is APPEND-ONLY: a re-fetch of the same DOI records a NEW
//!   observation row (the evidence history), never an overwrite — so
//!   [`SqliteStorage::list_external_facts`] can replay the full trail.
//! - `doi_nodes` is IDEMPOTENT per `(doi, scope, node)` via `ON CONFLICT DO
//!   NOTHING`: re-binding a paper re-ingested at the same DOI is a benign
//!   no-op, never a fail-loud conflict. A DOI MAY still bind multiple distinct
//!   nodes.
//!
//! Storage stays domain-neutral: `fact_kind`/`payload_json` are OPAQUE strings
//! (the retraction vocabulary + veracity mapping are the ingest/concept layer's
//! job, Wt2c1/Wt2c2), never interpreted here.

use hylla_storage::{DoiBinding, ExternalFact};

use crate::{SqliteError, SqliteStorage, scope_columns};

impl SqliteStorage {
    /// Appends `facts` to the `external_facts` side-store in ONE transaction
    /// (all-or-nothing, so a mid-batch failure never leaves a partial evidence
    /// trail). Append-only: no dedup, no upsert — a duplicate fact is a real
    /// second observation and is stored as such (the caller owns
    /// "same-DOI-again" semantics). An empty `facts` slice is a no-op success
    /// (nothing to observe is not an error).
    ///
    /// `retrieved_at` is stored in the one stored time form
    /// ([`hylla_sqlite::utc`]) and read back as the same epoch millis.
    ///
    /// # Errors
    /// [`SqliteError::Time`] for a `retrieved_at` outside the years 0000 to
    /// 9999, with nothing written; [`SqliteError::Backend`] on a SQLite
    /// driver/transaction failure — the whole batch rolls back.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn record_external_facts(&self, facts: &[ExternalFact]) -> Result<(), SqliteError> {
        if facts.is_empty() {
            return Ok(());
        }
        // Every instant is checked before the transaction opens, so one
        // unstorable time writes none of the batch.
        let facts = facts
            .iter()
            .map(|fact| {
                Ok((
                    fact.clone(),
                    hylla_sqlite::utc::format_ms(fact.retrieved_at)?,
                ))
            })
            .collect::<Result<Vec<_>, SqliteError>>()?;
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                for (fact, retrieved_at) in &facts {
                    tx.execute(
                        "INSERT INTO external_facts
                    (doi, fact_kind, source, payload_json, retrieved_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
                        (
                            fact.doi.as_str(),
                            fact.fact_kind.as_str(),
                            fact.source.as_str(),
                            fact.payload_json.as_str(),
                            retrieved_at.as_str(),
                        ),
                    )?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Reads every [`ExternalFact`] recorded for `doi`, cursor-drained to
    /// completion (NO implicit cap), ascending by
    /// `(retrieved_at, rowid)` so same-instant appends keep insertion order.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a SQLite driver failure.
    pub async fn list_external_facts(&self, doi: &str) -> Result<Vec<ExternalFact>, SqliteError> {
        let doi = doi.to_owned();
        self.conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT doi, fact_kind, source, payload_json, retrieved_at
                 FROM external_facts WHERE doi = ?1
                 ORDER BY retrieved_at ASC, rowid ASC",
                )?;
                let mut rows = stmt.query([doi.as_str()])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    out.push(ExternalFact {
                        doi: row.get(0)?,
                        fact_kind: row.get(1)?,
                        source: row.get(2)?,
                        payload_json: row.get(3)?,
                        retrieved_at: hylla_sqlite::utc::parse_ms(&row.get::<_, String>(4)?)?,
                    });
                }
                Ok(out)
            })
            .await
    }

    /// Records a DOI↔node binding, idempotent per `(doi, scope, node)` via
    /// `ON CONFLICT DO NOTHING` (a benign re-bind is a no-op, never a conflict).
    /// The node's [`hylla_model::Scope`] renders to the same `(scope_kind,
    /// artifact_id, branch)` columns [`crate::apply`] writes ([`scope_columns`]),
    /// so the binding round-trips symmetric with every other stored node ref.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] on a SQLite driver failure.
    /// [`SqliteError::SchemaTooOld`] or [`SqliteError::SchemaTooNew`] for an unsupported stamp,
    /// read again under the write lock; nothing is written.
    pub async fn record_doi_binding(
        &self,
        doi: &str,
        scope: &hylla_model::Scope,
        node_id: &hylla_model::NodeId,
    ) -> Result<(), SqliteError> {
        let (doi, scope, node_id) = (doi.to_owned(), scope.clone(), node_id.clone());
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (scope_kind, artifact_id, branch) = scope_columns(&scope);
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                tx.execute(
                    "INSERT INTO doi_nodes (doi, scope_kind, artifact_id, branch, node_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(doi, scope_kind, artifact_id, branch, node_id) DO NOTHING",
                    (
                        doi.as_str(),
                        scope_kind,
                        artifact_id,
                        branch,
                        node_id.as_str(),
                    ),
                )?;
                tx.commit()?;
                Ok(())
            })
            .await
    }

    /// Reads every [`DoiBinding`] recorded for `doi`, cursor-drained (NO
    /// implicit cap). Each stored `scope_kind`/`node_id` is reconstructed back
    /// through the SAME column contract [`crate::apply`] wrote it under, so a
    /// binding round-trips byte-identical.
    ///
    /// # Errors
    /// - [`SqliteError::CorruptRow`] if a stored `scope_kind` is neither
    ///   `"artifact"` nor `"corpus"`, or a stored `node_id`/`artifact_id`
    ///   column no longer reconstructs a valid ref — a row written by something
    ///   other than [`Self::record_doi_binding`]'s own writer.
    /// - [`SqliteError::Backend`] on a SQLite driver failure.
    pub async fn doi_bindings(&self, doi: &str) -> Result<Vec<DoiBinding>, SqliteError> {
        let doi = doi.to_owned();
        self.conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(
                    "SELECT scope_kind, artifact_id, branch, node_id
                 FROM doi_nodes WHERE doi = ?1
                 ORDER BY scope_kind ASC, artifact_id ASC, branch ASC, node_id ASC",
                )?;
                let mut rows = stmt.query([doi.as_str()])?;
                let mut out = Vec::new();
                while let Some(row) = rows.next()? {
                    let scope_kind: String = row.get(0)?;
                    let artifact_id: String = row.get(1)?;
                    let branch: String = row.get(2)?;
                    let node_raw: String = row.get(3)?;
                    let scope = scope_from_columns(&scope_kind, &artifact_id, &branch)?;
                    let node_id = crate::search::parse_node_id(&node_raw)?;
                    out.push(DoiBinding {
                        doi: doi.clone(),
                        scope,
                        node_id,
                    });
                }
                Ok(out)
            })
            .await
    }
}

/// Reconstructs a [`hylla_model::Scope`] from its stored `(scope_kind,
/// artifact_id, branch)` columns — the read inverse of [`scope_columns`].
///
/// Kept local (a small, exact mirror of `reads::scope_from_columns`) so this
/// side-store module reconstructs scopes through the public [`ArtifactRef`]
/// constructor without reaching into `reads`'s private helper.
///
/// [`ArtifactRef`]: hylla_model::ArtifactRef
fn scope_from_columns(
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
) -> Result<hylla_model::Scope, SqliteError> {
    match scope_kind {
        "artifact" => {
            let r = hylla_model::ArtifactRef::new(artifact_id, branch)
                .map_err(|e| SqliteError::CorruptRow(e.to_string()))?;
            Ok(hylla_model::Scope::Artifact(r))
        }
        "corpus" => Ok(hylla_model::Scope::Corpus),
        other => Err(SqliteError::CorruptRow(format!(
            "unknown stored scope_kind in doi_nodes: {other:?}"
        ))),
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeIdBuilder, Scope};
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    fn fact(doi: &str, kind: &str, at: i64) -> ExternalFact {
        ExternalFact {
            doi: doi.to_owned(),
            fact_kind: kind.to_owned(),
            source: "retraction-watch".to_owned(),
            payload_json: r#"{"nature":"Retraction"}"#.to_owned(),
            retrieved_at: at,
        }
    }

    /// `(retrieved_at, uuid)` as stored, by rowid.
    async fn stored_times(storage: &SqliteStorage) -> Vec<(String, String)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT retrieved_at, uuid FROM external_facts ORDER BY rowid",
                (),
            )
            .await
            .expect("rows");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push((row.get(0).expect("time"), row.get(1).expect("uuid")));
        }
        out
    }

    /// A retrieval time is stored in the one stored form and reads back as
    /// the millis it was given.
    #[tokio::test]
    async fn a_retrieval_time_is_stored_in_the_one_form() {
        let storage = store().await;
        storage
            .record_external_facts(&[fact("10.1/a", "retraction", 1_760_051_560_503)])
            .await
            .expect("record");
        let stored = stored_times(&storage).await;
        assert_eq!(stored[0].0, "2025-10-09T23:12:40.503Z");
        assert_eq!(stored[0].1.len(), 36);
        assert_eq!(
            storage.list_external_facts("10.1/a").await.expect("list")[0].retrieved_at,
            1_760_051_560_503
        );
    }

    /// A time no four-digit year can hold has no stored form, so the whole
    /// batch is refused and nothing is written.
    #[tokio::test]
    async fn an_unstorable_retrieval_time_writes_none_of_the_batch() {
        let storage = store().await;
        let err = storage
            .record_external_facts(&[fact("10.1/a", "r", 1), fact("10.1/a", "r", i64::MAX)])
            .await
            .expect_err("refused");
        assert!(matches!(err, SqliteError::Time(_)), "{err:?}");
        assert!(stored_times(&storage).await.is_empty());
    }

    /// Facts written as epoch millis before the one stored form are
    /// converted in place on open, each keeping its instant, its order and
    /// its rowid, and each gaining a uuid.
    #[tokio::test]
    async fn legacy_millisecond_facts_convert_on_open() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE external_facts (
                     rowid INTEGER PRIMARY KEY,
                     doi TEXT NOT NULL,
                     fact_kind TEXT NOT NULL,
                     source TEXT NOT NULL,
                     payload_json TEXT NOT NULL,
                     retrieved_at INTEGER NOT NULL
                 );
                 CREATE INDEX idx_external_facts_doi
                     ON external_facts (doi, retrieved_at, rowid);
                 INSERT INTO external_facts VALUES
                     (7, '10.1/a', 'r', 's', '{}', 200),
                     (9, '10.1/a', 'r', 's', '{}', 1760051560503),
                     (11, '10.1/a', 'r', 's', '{}', 100);",
            )
            .await
            .expect("legacy facts");
        crate::schema::stamp_seeded_shape_current(&storage).await;

        storage.ensure_schema().await.expect("upgrade");

        let stored = stored_times(&storage).await;
        assert_eq!(
            stored.iter().map(|(t, _)| t.as_str()).collect::<Vec<_>>(),
            [
                "1970-01-01T00:00:00.200Z",
                "2025-10-09T23:12:40.503Z",
                "1970-01-01T00:00:00.100Z",
            ]
        );
        assert!(stored.iter().all(|(_, uuid)| uuid.len() == 36));
        let listed: Vec<i64> = storage
            .list_external_facts("10.1/a")
            .await
            .expect("list")
            .iter()
            .map(|f| f.retrieved_at)
            .collect();
        assert_eq!(listed, [100, 200, 1_760_051_560_503], "time order kept");
        storage.ensure_schema().await.expect("reopen is a no-op");
        assert_eq!(stored_times(&storage).await, stored);
    }

    /// A legacy millisecond value no four-digit year can hold refuses the
    /// conversion by row, leaving the legacy table as it was.
    #[tokio::test]
    async fn an_unstorable_legacy_time_refuses_the_conversion() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE external_facts (
                     rowid INTEGER PRIMARY KEY,
                     doi TEXT NOT NULL,
                     fact_kind TEXT NOT NULL,
                     source TEXT NOT NULL,
                     payload_json TEXT NOT NULL,
                     retrieved_at INTEGER NOT NULL
                 );
                 INSERT INTO external_facts VALUES
                     (1, '10.1/a', 'r', 's', '{}', 200),
                     (2, '10.1/a', 'r', 's', '{}', -62167219200001);",
            )
            .await
            .expect("legacy facts");
        crate::schema::stamp_seeded_shape_current(&storage).await;
        let err = storage
            .ensure_schema()
            .await
            .expect_err("year -1 has no stored form");
        let SqliteError::CorruptRow(detail) = &err else {
            panic!("expected CorruptRow, got {err:?}");
        };
        assert!(detail.contains("row 2"), "{detail}");
        let mut rows = storage
            .conn
            .query("SELECT typeof(retrieved_at) FROM external_facts", ())
            .await
            .expect("rows");
        while let Some(row) = rows.next().await.expect("row") {
            assert_eq!(row.get::<String>(0).expect("type"), "integer");
        }
    }

    #[tokio::test]
    async fn record_then_list_facts_ordered_by_retrieved_at_then_insertion() {
        let storage = store().await;
        // Append out of time order; a same-instant pair proves the rowid
        // tiebreak keeps insertion order.
        storage
            .record_external_facts(&[
                fact("10.1/a", "retracted", 200),
                fact("10.1/a", "concern", 100),
                fact("10.1/a", "reinstated", 100),
            ])
            .await
            .expect("record");

        let facts = storage.list_external_facts("10.1/a").await.expect("list");
        let kinds: Vec<&str> = facts.iter().map(|f| f.fact_kind.as_str()).collect();
        // (100, insert#2) concern, (100, insert#3) reinstated, (200) retracted.
        assert_eq!(kinds, vec!["concern", "reinstated", "retracted"]);
        // Payload round-trips byte-exact (opaque to storage).
        assert_eq!(facts[0].payload_json, r#"{"nature":"Retraction"}"#);
    }

    #[tokio::test]
    async fn list_facts_isolates_by_doi_and_absent_doi_is_empty() {
        let storage = store().await;
        storage
            .record_external_facts(&[fact("10.1/a", "retracted", 1), fact("10.2/b", "concern", 1)])
            .await
            .expect("record");
        assert_eq!(
            storage.list_external_facts("10.1/a").await.unwrap().len(),
            1
        );
        assert_eq!(
            storage.list_external_facts("10.2/b").await.unwrap().len(),
            1
        );
        assert!(
            storage
                .list_external_facts("10.9/none")
                .await
                .expect("absent doi reads empty, never errors")
                .is_empty()
        );
    }

    #[tokio::test]
    async fn duplicate_fact_append_is_a_second_row_not_deduped() {
        let storage = store().await;
        let f = fact("10.1/a", "retracted", 5);
        storage
            .record_external_facts(std::slice::from_ref(&f))
            .await
            .unwrap();
        storage
            .record_external_facts(std::slice::from_ref(&f))
            .await
            .unwrap();
        // Append-only: a re-observed DOI is TWO rows (evidence history), not one.
        assert_eq!(
            storage.list_external_facts("10.1/a").await.unwrap(),
            vec![f.clone(), f]
        );
    }

    #[tokio::test]
    async fn empty_facts_batch_is_noop_success() {
        let storage = store().await;
        storage
            .record_external_facts(&[])
            .await
            .expect("empty batch is Ok");
        assert!(
            storage
                .list_external_facts("10.1/a")
                .await
                .unwrap()
                .is_empty()
        );
    }

    #[tokio::test]
    async fn doi_binding_round_trips_artifact_and_corpus_scopes() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let paper = NodeIdBuilder::new(&artifact).segment("paper").build();
        let concept = NodeIdBuilder::new(&artifact).segment("concept").build();

        storage
            .record_doi_binding("10.1/a", &Scope::Artifact(artifact.clone()), &paper)
            .await
            .expect("bind artifact-scope paper");
        storage
            .record_doi_binding("10.1/a", &Scope::Corpus, &concept)
            .await
            .expect("bind corpus-scope node");

        let bindings = storage.doi_bindings("10.1/a").await.expect("read bindings");
        assert_eq!(bindings.len(), 2, "a DOI may bind multiple distinct nodes");
        assert!(bindings.contains(&DoiBinding {
            doi: "10.1/a".to_owned(),
            scope: Scope::Artifact(artifact),
            node_id: paper,
        }));
        assert!(bindings.contains(&DoiBinding {
            doi: "10.1/a".to_owned(),
            scope: Scope::Corpus,
            node_id: concept,
        }));
    }

    #[tokio::test]
    async fn re_binding_same_pair_is_idempotent_noop() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let paper = NodeIdBuilder::new(&artifact).segment("paper").build();
        storage
            .record_doi_binding("10.1/a", &Scope::Artifact(artifact.clone()), &paper)
            .await
            .unwrap();
        // A benign repeat (paper re-ingested at the same DOI) — no conflict.
        storage
            .record_doi_binding("10.1/a", &Scope::Artifact(artifact), &paper)
            .await
            .expect("re-binding the same pair is idempotent, never a conflict");
        assert_eq!(storage.doi_bindings("10.1/a").await.unwrap().len(), 1);
    }

    #[tokio::test]
    async fn doi_bindings_isolate_by_doi_and_absent_is_empty() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let n = NodeIdBuilder::new(&artifact).segment("p").build();
        storage
            .record_doi_binding("10.1/a", &Scope::Artifact(artifact), &n)
            .await
            .unwrap();
        assert_eq!(storage.doi_bindings("10.1/a").await.unwrap().len(), 1);
        assert!(storage.doi_bindings("10.9/none").await.unwrap().is_empty());
    }

    /// Side-store isolation invariant (acceptance item 4): neither an
    /// external-fact append nor a `--doi` bind writes a single `nodes`/`edges`
    /// row — the fact store is provenance, NOT graph content.
    #[tokio::test]
    async fn side_store_writes_touch_zero_graph_rows() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let n = NodeIdBuilder::new(&artifact).segment("p").build();
        storage
            .record_external_facts(&[fact("10.1/a", "retracted", 1)])
            .await
            .unwrap();
        storage
            .record_doi_binding("10.1/a", &Scope::Artifact(artifact), &n)
            .await
            .unwrap();

        for table in ["nodes", "edges"] {
            let mut rows = storage
                .conn
                .query(&format!("SELECT count(*) FROM {table}"), ())
                .await
                .expect("count");
            let count: i64 = rows
                .next()
                .await
                .expect("row")
                .expect("count row")
                .get(0)
                .expect("count col");
            assert_eq!(
                count, 0,
                "{table} must have zero rows from side-store writes"
            );
        }
    }

    /// A hand-corrupt `doi_nodes` row (unknown `scope_kind`) fails LOUD through
    /// hydration — never a silent scope default. The writer can never produce
    /// this, so it is hand-seeded.
    #[tokio::test]
    async fn corrupt_scope_kind_in_doi_nodes_is_typed_fail_loud() {
        let storage = store().await;
        storage
            .conn
            .execute(
                "INSERT INTO doi_nodes (doi, scope_kind, artifact_id, branch, node_id)
                 VALUES ('10.1/a', 'galaxy', 'github.com/me/foo', 'main', 'github.com/me/foo@main/p')",
                (),
            )
            .await
            .expect("seed corrupt row");
        let err = storage
            .doi_bindings("10.1/a")
            .await
            .expect_err("unknown scope_kind must fail loud");
        assert!(matches!(err, SqliteError::CorruptRow(_)));
    }
}
