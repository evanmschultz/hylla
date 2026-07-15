//! Vector search — the [`hylla_storage::VectorIndex`] capability the
//! embedded libsql adapter advertises via `Storage::vector()`.
//!
//! libsql's bundled SQLite fork ships native vector functions with no extra
//! compile flag (per `tech_apis.md`'s pre-flight digest, itself grounded in
//! the fork's own test suite + libsql's docs). This module reconciles the
//! exact literal tokens LIVE (see
//! [`vector_column_index_and_top_k_syntax_works_live`], written first):
//! `F32_BLOB(n)`/`FLOAT32(n)` as the column type, `vector(...)` to parse a
//! JSON-array literal into that column type, `libsql_vector_idx(col)` as the
//! index expression, and `vector_top_k('idx', vector(...), k)` as the
//! ANN query — a table-valued function whose output column is literally
//! named `rowid`, joined back here to `node_embeddings` to recover which
//! node it belongs to.
//!
//! `node_embeddings` is deliberately a standalone table (not a column added
//! to `nodes`, which lives in `crate::schema` — out of this unit's file
//! scope): no unit before this one populates it, and none of this crate's
//! *write* path (`crate::apply`) is in scope here either, so `top_k` on a
//! fresh store legitimately answers "zero neighbors" — the storage contract
//! suite's own doc comment confirms this is a capability smoke check, not an
//! accuracy check ("out of scope for this generic port-level suite").
//! Wiring embedding writes through `apply`/the LLM seam is later work.

use std::num::NonZeroU32;

use async_trait::async_trait;
use hylla_model::{Scope, SearchHit};
use hylla_storage::{StorageError, VectorIndex};
use libsql::{Row, Value};

use crate::search::parse_node_id;
use crate::{LibsqlError, LibsqlStorage, scope_columns};

/// The fixed dimensionality this MVP unit's vector index is built for.
///
/// `F32_BLOB(n)`/`libsql_vector_idx` require a column with a single fixed
/// `n` at table-creation time — real per-model dimensionality (SPEC
/// §1.1.25 PER-MODEL THRESHOLDS is about analogy-judge thresholds, not
/// embedding width, but the same "don't hardcode a universal constant"
/// spirit applies) is future work threaded from the `Embedder` config once
/// that seam lands; this unit exists to prove the storage-level SQL surface
/// works, not to wire a real embedder.
pub(crate) const EMBEDDING_DIM: usize = 8;

/// The `node_embeddings` table + its `libsql_vector_idx` ANN index, run once
/// by [`LibsqlStorage::ensure_vector_schema`].
const VECTOR_SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS node_embeddings (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    embedding F32_BLOB(8) NOT NULL,
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id)
);

CREATE INDEX IF NOT EXISTS node_embeddings_vec_idx
    ON node_embeddings (libsql_vector_idx(embedding));
"#;

impl LibsqlStorage {
    /// Idempotently creates the vector table + ANN index. Safe to call on an
    /// already-initialized database.
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] if the underlying `execute_batch`
    /// call fails.
    pub async fn ensure_vector_schema(&self) -> Result<(), LibsqlError> {
        self.conn.execute_batch(VECTOR_SCHEMA_SQL).await?;
        Ok(())
    }
}

#[async_trait]
impl VectorIndex for LibsqlStorage {
    /// Returns the `k` nearest [`SearchHit`]s to `embedding` via
    /// `vector_top_k`, optionally restricted to `scope`.
    ///
    /// # Errors
    /// Returns [`StorageError::Backend`] wrapping
    /// [`LibsqlError::EmbeddingDimensionMismatch`] if `embedding.len() !=
    /// EMBEDDING_DIM` — rejected loudly rather than silently padded or
    /// truncated, which would corrupt cosine-distance semantics. Also
    /// returns [`StorageError::Backend`] on a libsql/vector query failure.
    async fn top_k(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
    ) -> Result<Vec<SearchHit>, StorageError> {
        if embedding.len() != EMBEDDING_DIM {
            return Err(LibsqlError::EmbeddingDimensionMismatch {
                expected: EMBEDDING_DIM,
                actual: embedding.len(),
            }
            .into());
        }

        let literal = vector_literal(embedding);
        let mut clauses = Vec::new();
        let mut scope_params: Vec<Value> = Vec::new();

        if let Some(scope) = scope {
            let (scope_kind, artifact_id, branch) = scope_columns(scope);
            clauses.push("n.scope_kind = ?".to_string());
            scope_params.push(Value::Text(scope_kind.to_string()));
            clauses.push("n.artifact_id = ?".to_string());
            scope_params.push(Value::Text(artifact_id.to_string()));
            clauses.push("n.branch = ?".to_string());
            scope_params.push(Value::Text(branch.to_string()));
        }

        let where_extra = if clauses.is_empty() {
            String::new()
        } else {
            format!(" AND {}", clauses.join(" AND "))
        };

        // `vector_top_k`'s own `k` argument bounds how many of the
        // GLOBALLY nearest rows the ANN index returns, computed BEFORE the
        // `WHERE n.scope_kind = ...` clause below ever runs — post-filtering
        // that already-globally-truncated candidate set can silently
        // under-return a scoped caller's true in-scope top-k (a candidate
        // that ranks outside the global top-`k` but IS the true in-scope
        // top-`k` would never even reach the WHERE clause to be counted).
        // When a scope filter is present there is no way to push it into
        // `vector_top_k` itself (the table-valued function has no scope
        // argument), so the candidate pool asked of it is widened to cover
        // every row in `node_embeddings` — guaranteeing the WHERE-filtered,
        // rowid-ordered-by-distance result taking the first `k` rows is the
        // TRUE scoped top-k, never a silent undercount. Unscoped calls keep
        // asking for exactly `k` since no post-filtering happens there.
        let fetch_k: i64 = if scope.is_some() {
            let mut count_rows = self
                .conn
                .query("SELECT COUNT(*) FROM node_embeddings", ())
                .await
                .map_err(LibsqlError::from)?;
            let total: i64 = match count_rows.next().await.map_err(LibsqlError::from)? {
                Some(row) => row.get(0).map_err(LibsqlError::from)?,
                None => 0,
            };
            if total == 0 {
                return Ok(Vec::new());
            }
            total
        } else {
            i64::from(k.get())
        };

        let mut params: Vec<Value> = vec![Value::Text(literal), Value::Integer(fetch_k)];
        params.extend(scope_params);
        params.push(Value::Integer(i64::from(k.get())));

        let sql = format!(
            "SELECT n.node_id
             FROM vector_top_k('node_embeddings_vec_idx', vector(?1), ?2) AS v
             JOIN node_embeddings n ON n.rowid = v.rowid
             WHERE 1 = 1{where_extra}
             LIMIT ?"
        );

        let mut rows = self
            .conn
            .query(&sql, params)
            .await
            .map_err(LibsqlError::from)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(LibsqlError::from)? {
            out.push(embedding_row_to_hit(&row).map_err(StorageError::from)?);
        }
        Ok(out)
    }
}

impl LibsqlStorage {
    /// Inserts or overwrites one node's embedding, so tests (and, later,
    /// the LLM/enrich seam) can populate `node_embeddings` for real
    /// `top_k` recall — the write side this MVP unit needs to prove the
    /// full round trip live, even though full production wiring through
    /// `crate::apply` is later work (see this module's doc comment).
    ///
    /// # Errors
    /// Returns [`LibsqlError::EmbeddingDimensionMismatch`] if
    /// `embedding.len() != EMBEDDING_DIM`, or [`LibsqlError::Backend`] on a
    /// libsql failure.
    pub async fn upsert_node_embedding(
        &self,
        scope: &Scope,
        node_id: &hylla_model::NodeId,
        embedding: &[f32],
    ) -> Result<(), LibsqlError> {
        if embedding.len() != EMBEDDING_DIM {
            return Err(LibsqlError::EmbeddingDimensionMismatch {
                expected: EMBEDDING_DIM,
                actual: embedding.len(),
            });
        }
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let literal = vector_literal(embedding);
        self.conn
            .execute(
                "INSERT INTO node_embeddings (scope_kind, artifact_id, branch, node_id, embedding)
                 VALUES (?1, ?2, ?3, ?4, vector(?5))
                 ON CONFLICT (scope_kind, artifact_id, branch, node_id) DO UPDATE SET
                    embedding = vector(?5)",
                (
                    scope_kind,
                    artifact_id,
                    branch,
                    node_id.as_str(),
                    literal.as_str(),
                ),
            )
            .await?;
        Ok(())
    }
}

/// Renders `embedding` as the `[f1,f2,...]` JSON-array text `vector(...)`
/// parses.
fn vector_literal(embedding: &[f32]) -> String {
    let parts: Vec<String> = embedding.iter().map(f32::to_string).collect();
    format!("[{}]", parts.join(","))
}

/// Reconstructs one [`SearchHit`] from a `top_k` result row.
///
/// `kind`/`name` are not stored in `node_embeddings` (this table is
/// purely a vector index, not a graph projection), so both are left empty
/// rather than joined back to `nodes` — a caller wanting the full node
/// looks it up via `Storage::get_node(scope, hit.id)`; `score` is `0.0` for
/// the same reason (`vector_top_k` ranks by ordinal position, not an
/// exposed distance column — see this module's doc comment on the
/// capability-smoke-only scope of this unit).
fn embedding_row_to_hit(row: &Row) -> Result<SearchHit, LibsqlError> {
    let node_id: String = row.get(0)?;
    let id = parse_node_id(&node_id)?;
    Ok(SearchHit {
        id,
        kind: "".into(),
        name: "".into(),
        language: None,
        score: 0.0,
        // `node_embeddings` is a pure vector index, not a graph projection —
        // like `kind`/`name`/`score`, `veracity` is left unset here; a caller
        // wanting it looks the node up via `get_node`.
        veracity: None,
    })
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeIdBuilder};
    use pretty_assertions::assert_eq;

    use super::*;

    async fn store() -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .ensure_vector_schema()
            .await
            .expect("ensure_vector_schema");
        storage
    }

    /// The acceptance test this unit exists for: PROVE, live against the
    /// real libsql-bundled fork, the exact literal tokens
    /// `F32_BLOB`/`vector`/`libsql_vector_idx`/`vector_top_k` all work
    /// together — written FIRST, standalone (no dependency on
    /// `node_embeddings`'s real schema/columns).
    #[tokio::test]
    async fn vector_column_index_and_top_k_syntax_works_live() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch("CREATE TABLE probe_vec (v F32_BLOB(3))")
            .await
            .expect("F32_BLOB(n) column type must be supported live");
        storage
            .conn
            .execute("INSERT INTO probe_vec VALUES (vector('[1,2,3]'))", ())
            .await
            .expect("vector(...) literal insert");
        storage
            .conn
            .execute_batch("CREATE INDEX probe_vec_idx ON probe_vec (libsql_vector_idx(v))")
            .await
            .expect("libsql_vector_idx(...) index expression must be supported live");

        let mut rows = storage
            .conn
            .query(
                "SELECT rowid FROM vector_top_k('probe_vec_idx', vector('[1,2,3]'), 1)",
                (),
            )
            .await
            .expect("vector_top_k(...) table-valued query");
        let row = rows
            .next()
            .await
            .expect("row fetch")
            .expect("vector_top_k must return the single indexed row");
        let rowid: i64 = row.get(0).expect("rowid column");
        assert_eq!(rowid, 1);
    }

    #[tokio::test]
    async fn ensure_vector_schema_is_idempotent() {
        let storage = store().await;
        storage
            .ensure_vector_schema()
            .await
            .expect("second ensure_vector_schema call must not error");
    }

    #[tokio::test]
    async fn top_k_on_an_empty_index_returns_no_neighbors_without_erroring() {
        let storage = store().await;
        let k = NonZeroU32::new(3).unwrap();
        let hits = storage
            .top_k(&[0.0; EMBEDDING_DIM], k, None)
            .await
            .expect("top_k on an empty index must not error");
        assert!(hits.is_empty());
    }

    #[tokio::test]
    async fn top_k_rejects_a_mismatched_embedding_dimension() {
        let storage = store().await;
        let k = NonZeroU32::new(1).unwrap();
        let err = storage
            .top_k(&[0.0; EMBEDDING_DIM + 1], k, None)
            .await
            .unwrap_err();
        assert!(matches!(err, StorageError::Backend(_)));
    }

    #[tokio::test]
    async fn top_k_recalls_a_real_upserted_embedding() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();

        let mut embedding = [0.0_f32; EMBEDDING_DIM];
        embedding[0] = 1.0;
        storage
            .upsert_node_embedding(&scope, &id, &embedding)
            .await
            .expect("upsert_node_embedding");

        let k = NonZeroU32::new(1).unwrap();
        let hits = storage
            .top_k(&embedding, k, Some(&scope))
            .await
            .expect("top_k");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, id);
    }

    #[tokio::test]
    async fn top_k_is_scoped_and_excludes_other_artifacts() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-scope-a", "main").unwrap();
        let other = ArtifactRef::new("github.com/hylla-io/vector-scope-b", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let other_scope = Scope::Artifact(other.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();
        let other_id = NodeIdBuilder::new(&other).segment("thing").build();

        let embedding = [1.0_f32; EMBEDDING_DIM];
        storage
            .upsert_node_embedding(&scope, &id, &embedding)
            .await
            .unwrap();
        storage
            .upsert_node_embedding(&other_scope, &other_id, &embedding)
            .await
            .unwrap();

        let k = NonZeroU32::new(10).unwrap();
        let hits = storage.top_k(&embedding, k, Some(&scope)).await.unwrap();
        assert!(hits.iter().any(|h| h.id == id));
        assert!(
            !hits.iter().any(|h| h.id == other_id),
            "a scope-filtered top_k must never surface a hit from a different artifact"
        );
    }

    /// Reproduces the exact silent-undercount bug this unit's fix round
    /// exists to close: a scope with fewer true candidates than `k`, sharing
    /// the table with a much larger, CLOSER-to-the-query decoy scope. A
    /// naive "ask `vector_top_k` for `k` globally, then WHERE-filter by
    /// scope" implementation truncates the ANN candidate pool to the decoy
    /// scope's rows before the scope filter ever runs, silently returning
    /// far fewer than the true in-scope nearest-k with no error/flag. This
    /// asserts the fixed implementation recalls every true in-scope
    /// candidate regardless of how many closer out-of-scope rows exist.
    #[tokio::test]
    async fn top_k_recalls_every_true_in_scope_candidate_despite_closer_decoys() {
        let storage = store().await;
        let target_artifact = ArtifactRef::new("github.com/hylla-io/vector-target", "main")
            .expect("valid artifact ref");
        let decoy_artifact = ArtifactRef::new("github.com/hylla-io/vector-decoy", "main")
            .expect("valid artifact ref");
        let target_scope = Scope::Artifact(target_artifact.clone());
        let decoy_scope = Scope::Artifact(decoy_artifact.clone());

        // The query vector.
        let query = [0.0_f32; EMBEDDING_DIM];

        // Three true in-scope candidates, each a real but non-zero distance
        // from the query.
        let mut target_ids = Vec::new();
        for i in 0..3 {
            let id = NodeIdBuilder::new(&target_artifact)
                .segment(format!("target-{i}"))
                .build();
            let mut e = [0.5_f32; EMBEDDING_DIM];
            e[0] = i as f32 * 0.01;
            storage
                .upsert_node_embedding(&target_scope, &id, &e)
                .await
                .expect("upsert target embedding");
            target_ids.push(id);
        }

        // Fifteen out-of-scope decoys, each STRICTLY CLOSER to the query
        // than every in-scope candidate above — exactly the crowding
        // scenario the bug manifested under.
        for i in 0..15 {
            let id = NodeIdBuilder::new(&decoy_artifact)
                .segment(format!("decoy-{i}"))
                .build();
            let mut e = [0.0_f32; EMBEDDING_DIM];
            e[0] = i as f32 * 0.0001;
            storage
                .upsert_node_embedding(&decoy_scope, &id, &e)
                .await
                .expect("upsert decoy embedding");
        }

        let k = NonZeroU32::new(10).unwrap();
        let hits = storage
            .top_k(&query, k, Some(&target_scope))
            .await
            .expect("top_k");

        for id in &target_ids {
            assert!(
                hits.iter().any(|h| &h.id == id),
                "true in-scope candidate {id:?} must be recalled even though 15 out-of-scope \
                 rows are all closer to the query — got {} hits: {hits:?}",
                hits.len()
            );
        }
        assert!(
            hits.iter().all(|h| target_ids.contains(&h.id)),
            "no decoy from the other scope may leak into a scope-filtered result"
        );
    }
}
