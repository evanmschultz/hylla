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

/// Renders the `node_embeddings` table + `libsql_vector_idx` ANN index DDL for
/// a CONFIGURED width `dim`.
///
/// `F32_BLOB(n)`/`libsql_vector_idx` require a single fixed `n` at table
/// creation — that `n` is a PARAMETER supplied via
/// [`LibsqlStorage::configure_embedding_dim`] (dim-as-parameter ruling
/// DL-88/89), never a hardcoded constant. `dim` is a `NonZeroU32` (`> 0` by
/// type) rendered directly into the DDL, so no SQL-injection surface exists
/// (an integer literal, not caller text).
fn vector_schema_sql(dim: NonZeroU32) -> String {
    format!(
        r#"
CREATE TABLE IF NOT EXISTS node_embeddings (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    embedding F32_BLOB({dim}) NOT NULL,
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id)
);

CREATE INDEX IF NOT EXISTS node_embeddings_vec_idx
    ON node_embeddings (libsql_vector_idx(embedding));
"#
    )
}

/// Extracts the `F32_BLOB(n)` / `FLOAT32(n)` width of the `embedding` COLUMN
/// specifically from a `node_embeddings` `CREATE TABLE` DDL, for the open-time
/// width-consistency check.
///
/// COLUMN-scoped, not first-vector-type-anywhere (the S3 mixed-width bypass): a
/// drifted table carrying an AUXILIARY vector column BEFORE `embedding` (`aux
/// F32_BLOB(8), embedding F32_BLOB(16)`) MUST report `16` — the width the ANN
/// index is physically built on — never the first `F32_BLOB(` token's `8`,
/// which would let a store configured at the aux width silently pass over a
/// wider real index. So the scan locates the `embedding` column name, then
/// parses the type token that immediately follows it.
///
/// Returns `None` if no `embedding` column with a parseable vector width is
/// found. The caller distinguishes ABSENT (no `sqlite_master` row) from
/// PRESENT-but-`None` (row exists, this returns `None`): the latter is a
/// drifted/foreign table and fails LOUD via
/// [`LibsqlError::VectorSchemaUnparseable`], NEVER treated as absent.
///
/// SQL identifiers/type names are CASE-INSENSITIVE (`f32_blob(16)` ==
/// `F32_BLOB(16)`, `Embedding` == `EMBEDDING`), so the scan runs on an
/// ASCII-uppercased copy (byte positions preserved). The `embedding` column is
/// matched at IDENTIFIER boundaries so the TABLE name `node_embeddings` — whose
/// `_EMBEDDINGS` substring is neither boundary-preceded (`_`) nor
/// boundary-followed (`S`) — can never be mistaken for the column.
fn parse_embedding_dim(create_sql: &str) -> Option<usize> {
    let upper = create_sql.to_ascii_uppercase();
    let bytes = upper.as_bytes();
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';

    let mut from = 0;
    while let Some(rel) = upper[from..].find("EMBEDDING") {
        let start = from + rel;
        let end = start + "EMBEDDING".len();
        // Always advance past this occurrence so a boundary miss (the table-name
        // substring) can't loop forever.
        from = start + 1;

        // Identifier-boundary check: the column token is exactly `EMBEDDING`,
        // never the `_EMBEDDINGS` inside the `NODE_EMBEDDINGS` table name.
        let before_ok = start == 0 || !is_ident(bytes[start - 1]);
        let after_ok = end >= bytes.len() || !is_ident(bytes[end]);
        if !(before_ok && after_ok) {
            continue;
        }

        // Parse the column TYPE immediately following the column name; the first
        // real `embedding` column with a recognized vector type wins.
        if let Some(n) = parse_leading_vector_width(&create_sql[end..]) {
            return Some(n);
        }
    }
    None
}

/// Reads a leading `F32_BLOB(n)` / `FLOAT32(n)` width from the start of a column
/// TYPE slice (the text immediately after a column NAME, after optional
/// whitespace).
///
/// Anchored with `strip_prefix` so the vector type must be the column's ACTUAL
/// type, not a later token elsewhere in the DDL — an `embedding BLOB` /
/// `embedding INTEGER` column yields `None` (recognized-vector-type absent),
/// and an `embedding F32_BLOB(notanumber)` yields `None` (type present but
/// width unparseable); both drive the caller's present-but-`None` fail-loud.
/// Case-insensitive on the type name; digits are ASCII in either case.
fn parse_leading_vector_width(after_col_name: &str) -> Option<usize> {
    let trimmed = after_col_name.trim_start();
    let upper = trimmed.to_ascii_uppercase();
    for token in ["F32_BLOB(", "FLOAT32("] {
        if let Some(rest) = upper.strip_prefix(token) {
            let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
            return digits.parse::<usize>().ok();
        }
    }
    None
}

impl LibsqlStorage {
    /// Idempotently creates the vector table + ANN index AT THE CONFIGURED
    /// WIDTH. Safe to call on an already-initialized database.
    ///
    /// Capability-ACTIVATION: does NOTHING when no width is configured — an
    /// unconfigured store is honestly vector-LESS (no `node_embeddings` table,
    /// [`crate::LibsqlStorage::vector`] probes `None`), never a silent
    /// default-width index. Called unconditionally by
    /// [`crate::LibsqlStorage::ensure_schema`], so the no-op keeps the whole
    /// `ensure_schema` path green on a vector-less store.
    ///
    /// When a width IS configured, OPENING AN EXISTING `node_embeddings` table
    /// whose `embedding`-column `F32_BLOB(n)` width differs from the configured
    /// one fails LOUD with [`LibsqlError::VectorDimMismatch`] (SPEC §6.3.2.5 —
    /// never a silent re-create / mixed-dimension index), detected by parsing
    /// the on-disk table DDL from `sqlite_master`.
    ///
    /// RACE SAFETY (S2): the pre-check (`existing_embedding_dim`) and the
    /// `CREATE TABLE IF NOT EXISTS` are NOT one atomic step — two
    /// independently-opened handles configured at different widths can BOTH
    /// observe the table absent, then serialize their creates so the second's
    /// `IF NOT EXISTS` silently no-ops over the first's table. A pre-check alone
    /// lets that loser advertise ITS configured width over the winner's
    /// physically-different table. So after the create this RE-CHECKS the ACTUAL
    /// on-disk width and fails loud on any drift — the invariant being: after
    /// `ensure_vector_schema` returns `Ok`, the on-disk `embedding` width equals
    /// the configured width, regardless of racing handles.
    ///
    /// # Errors
    /// - [`LibsqlError::VectorDimMismatch`] if an existing (or race-won) table's
    ///   width ≠ the configured width.
    /// - [`LibsqlError::VectorSchemaUnparseable`] if a pre-existing table is
    ///   present but its `embedding` width is unparseable.
    /// - [`LibsqlError::Backend`] if an underlying query/`execute_batch` fails.
    pub async fn ensure_vector_schema(&self) -> Result<(), LibsqlError> {
        let Some(dim) = self.embedding_dim() else {
            // Vector-less: no width configured, so create nothing (honest
            // capability-less, not a guessed default width).
            return Ok(());
        };
        let configured = dim.get() as usize;

        // PRE-CHECK: reject a pre-existing wrong-width (or unparseable) table
        // BEFORE the create batch runs — its `CREATE INDEX IF NOT EXISTS` would
        // otherwise bind the ANN index to the wrong-width table.
        if let Some(existing) = self.existing_embedding_dim().await?
            && existing != configured
        {
            return Err(LibsqlError::VectorDimMismatch {
                existing,
                configured,
            });
        }

        self.conn.execute_batch(&vector_schema_sql(dim)).await?;

        // RE-CHECK (race close): if a concurrently-opened handle created the
        // table at ITS width between our absent pre-check and here, our
        // `CREATE TABLE IF NOT EXISTS` silently no-opped — verify the width we
        // actually ended up sharing and fail loud on drift.
        self.verify_on_disk_width(configured).await
    }

    /// Re-reads the ACTUAL on-disk `embedding` width and fails loud if it
    /// differs from `configured`. The race-closing half of
    /// [`Self::ensure_vector_schema`], factored out so the
    /// both-handles-saw-absent create interleave is directly testable.
    ///
    /// # Errors
    /// - [`LibsqlError::VectorDimMismatch`] if the on-disk width ≠ `configured`
    ///   (a create-race loser sharing another handle's table).
    /// - [`LibsqlError::VectorSchemaMissing`] if the table is absent right after
    ///   a `CREATE TABLE IF NOT EXISTS` — an invariant violation (the create
    ///   would have errored), surfaced typed rather than as a silent `Ok`.
    /// - [`LibsqlError::VectorSchemaUnparseable`] / [`LibsqlError::Backend`] as
    ///   propagated by the on-disk width read.
    async fn verify_on_disk_width(&self, configured: usize) -> Result<(), LibsqlError> {
        match self.existing_embedding_dim().await? {
            Some(actual) if actual == configured => Ok(()),
            Some(actual) => Err(LibsqlError::VectorDimMismatch {
                existing: actual,
                configured,
            }),
            None => Err(LibsqlError::VectorSchemaMissing),
        }
    }

    /// Reads the `embedding`-column `F32_BLOB(n)` width of an EXISTING
    /// `node_embeddings` table from `sqlite_master`. Backs
    /// [`Self::ensure_vector_schema`]'s open-time width-consistency check.
    ///
    /// `Ok(None)` means the table is genuinely ABSENT (no `sqlite_master` row).
    /// A PRESENT table whose `embedding` width is unparseable is NOT collapsed
    /// into `None` — it fails LOUD with
    /// [`LibsqlError::VectorSchemaUnparseable`], so a drifted/foreign table
    /// (aux-column-first, mangled type) can never be silently reused under the
    /// configured width (the S3 bypass). Only true absence lets the caller
    /// proceed to create.
    ///
    /// # Errors
    /// - [`LibsqlError::VectorSchemaUnparseable`] if the table exists but its
    ///   `embedding` column width cannot be parsed.
    /// - [`LibsqlError::Backend`] if the `sqlite_master` query fails.
    async fn existing_embedding_dim(&self) -> Result<Option<usize>, LibsqlError> {
        let mut rows = self
            .conn
            .query(
                "SELECT sql FROM sqlite_master WHERE type='table' AND name='node_embeddings'",
                (),
            )
            .await?;
        match rows.next().await? {
            Some(row) => {
                let sql: String = row.get(0)?;
                match parse_embedding_dim(&sql) {
                    Some(width) => Ok(Some(width)),
                    None => Err(LibsqlError::VectorSchemaUnparseable { ddl: sql }),
                }
            }
            None => Ok(None),
        }
    }

    /// The CONFIGURED width, or a loud [`LibsqlError::VectorNotConfigured`].
    /// The inherent vector write/query methods call this instead of assuming a
    /// default width (dim = required parameter).
    fn require_dim(&self) -> Result<usize, LibsqlError> {
        self.embedding_dim()
            .map(|d| d.get() as usize)
            .ok_or(LibsqlError::VectorNotConfigured)
    }

    /// True iff the `node_embeddings` table physically exists, read from
    /// `sqlite_master`. Distinguishes a CONFIGURED-but-unrendered store
    /// (`configure_embedding_dim` ran AFTER `ensure_schema`) from a ready one
    /// WITHOUT string-matching libsql's untyped "no such table" — the structured
    /// signal backing [`Self::require_vector_ready`]'s typed footgun guard.
    ///
    /// # Errors
    /// [`LibsqlError::Backend`] if the `sqlite_master` query fails.
    async fn vector_table_present(&self) -> Result<bool, LibsqlError> {
        let mut rows = self
            .conn
            .query(
                "SELECT 1 FROM sqlite_master WHERE type='table' AND name='node_embeddings'",
                (),
            )
            .await?;
        Ok(rows.next().await?.is_some())
    }

    /// The CONFIGURED width, guarding BOTH failure modes an inherent vector op
    /// can hit before it ever touches `node_embeddings`: an UNSET width
    /// ([`LibsqlError::VectorNotConfigured`]) AND the configure-after-ensure
    /// footgun where the width is set but the DDL never ran
    /// ([`LibsqlError::VectorSchemaMissing`]). Every vector query/write funnels
    /// through here so the footgun surfaces as a typed, actionable error instead
    /// of libsql's opaque "no such table" wrapped in `Backend`.
    ///
    /// # Errors
    /// - [`LibsqlError::VectorNotConfigured`] if no width is configured.
    /// - [`LibsqlError::VectorSchemaMissing`] if the width is configured but the
    ///   `node_embeddings` table was never created (configure-after-ensure).
    /// - [`LibsqlError::Backend`] if the `sqlite_master` probe fails.
    async fn require_vector_ready(&self) -> Result<usize, LibsqlError> {
        let dim = self.require_dim()?;
        if !self.vector_table_present().await? {
            return Err(LibsqlError::VectorSchemaMissing);
        }
        Ok(dim)
    }
}

#[async_trait]
impl VectorIndex for LibsqlStorage {
    /// The CONFIGURED `F32_BLOB(n)` width. The `Storage::vector` probe only
    /// yields this `VectorIndex` once a width is set, so the configured value
    /// is always present here.
    fn dim(&self) -> NonZeroU32 {
        self.embedding_dim()
            .expect("vector() returns Some(&dyn VectorIndex) only when a width is configured")
    }

    /// Returns the `k` nearest [`SearchHit`]s to `embedding` via
    /// `vector_top_k`, optionally restricted to `scope`.
    ///
    /// # Errors
    /// Returns [`StorageError::Backend`] wrapping the typed, downcastable
    /// [`LibsqlError`] cause in every case: [`LibsqlError::EmbeddingDimensionMismatch`]
    /// if `embedding.len() !=` the configured width — rejected loudly rather than
    /// silently padded or truncated, which would corrupt cosine-distance
    /// semantics; [`LibsqlError::VectorNotConfigured`] if no width is set;
    /// [`LibsqlError::VectorSchemaMissing`] if the width is configured but the
    /// index DDL never ran (configure-after-ensure); or [`LibsqlError::Backend`]
    /// on a libsql/vector query failure.
    async fn top_k(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
    ) -> Result<Vec<SearchHit>, StorageError> {
        let dim = self
            .require_vector_ready()
            .await
            .map_err(StorageError::from)?;
        if embedding.len() != dim {
            return Err(LibsqlError::EmbeddingDimensionMismatch {
                expected: dim,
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
    /// Returns [`LibsqlError::VectorNotConfigured`] if no width is set,
    /// [`LibsqlError::VectorSchemaMissing`] if the width is configured but the
    /// index DDL never ran (configure-after-ensure),
    /// [`LibsqlError::EmbeddingDimensionMismatch`] if `embedding.len() !=` the
    /// configured width, or [`LibsqlError::Backend`] on a libsql failure.
    pub async fn upsert_node_embedding(
        &self,
        scope: &Scope,
        node_id: &hylla_model::NodeId,
        embedding: &[f32],
    ) -> Result<(), LibsqlError> {
        let dim = self.require_vector_ready().await?;
        if embedding.len() != dim {
            return Err(LibsqlError::EmbeddingDimensionMismatch {
                expected: dim,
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

    /// The width the generic vector tests parameterize on. Not `8` by any
    /// contract — just a concrete configured value proving the width is a
    /// parameter (the multi-dim tests exercise `3` and `1536` explicitly).
    const TEST_DIM: usize = 8;

    /// A schema-ready store CONFIGURED at `dim` before schema creation — the
    /// activation order every real caller uses (configure → ensure).
    async fn store_with_dim(dim: usize) -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(dim as u32).expect("dim > 0"))
            .expect("configure_embedding_dim");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    async fn store() -> LibsqlStorage {
        store_with_dim(TEST_DIM).await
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
            .top_k(&[0.0; TEST_DIM], k, None)
            .await
            .expect("top_k on an empty index must not error");
        assert!(hits.is_empty());
    }

    #[tokio::test]
    async fn top_k_rejects_a_mismatched_embedding_dimension() {
        let storage = store().await;
        let k = NonZeroU32::new(1).unwrap();
        let err = storage
            .top_k(&[0.0; TEST_DIM + 1], k, None)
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

        let mut embedding = [0.0_f32; TEST_DIM];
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

        let embedding = [1.0_f32; TEST_DIM];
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
        let query = [0.0_f32; TEST_DIM];

        // Three true in-scope candidates, each a real but non-zero distance
        // from the query.
        let mut target_ids = Vec::new();
        for i in 0..3 {
            let id = NodeIdBuilder::new(&target_artifact)
                .segment(format!("target-{i}"))
                .build();
            let mut e = [0.5_f32; TEST_DIM];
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
            let mut e = [0.0_f32; TEST_DIM];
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

    /// Acceptance (b): the width is a PARAMETER — a store configured at an
    /// arbitrary dim (`3` here, and `1536` = a real OpenAI embedding width in
    /// the sibling test) creates the `F32_BLOB(dim)` index and round-trips a
    /// `top_k` recall against a real upserted embedding of that same width.
    /// Proves nothing hardcodes `8`.
    async fn round_trip_at_dim(dim: usize) {
        use hylla_storage::Storage;

        let storage = store_with_dim(dim).await;
        assert_eq!(
            storage
                .vector()
                .expect("configured store backs a vector")
                .dim(),
            NonZeroU32::new(dim as u32).unwrap(),
            "dim() reports the configured width"
        );
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-dim", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();

        let mut embedding = vec![0.0_f32; dim];
        embedding[0] = 1.0;
        storage
            .upsert_node_embedding(&scope, &id, &embedding)
            .await
            .expect("upsert at configured dim");

        let k = NonZeroU32::new(1).unwrap();
        let hits = storage
            .top_k(&embedding, k, Some(&scope))
            .await
            .expect("top_k at configured dim");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, id);
    }

    #[tokio::test]
    async fn round_trips_at_dim_3() {
        round_trip_at_dim(3).await;
    }

    #[tokio::test]
    async fn round_trips_at_dim_1536() {
        round_trip_at_dim(1536).await;
    }

    /// Acceptance (e): an UNCONFIGURED store is honestly vector-LESS — no width
    /// set means `ensure_schema` succeeds creating NO `node_embeddings` table
    /// and the `Storage::vector` capability probe answers `None` (Nebula seam,
    /// never a silent default-width index).
    #[tokio::test]
    async fn unconfigured_store_is_vector_less() {
        use hylla_storage::Storage;

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema succeeds on a vector-less store");
        assert!(
            storage.vector().is_none(),
            "an unconfigured store must probe vector-less, not a default width"
        );
        // And no `node_embeddings` table was created.
        let mut rows = storage
            .conn
            .query(
                "SELECT name FROM sqlite_master WHERE type='table' AND name='node_embeddings'",
                (),
            )
            .await
            .expect("query sqlite_master");
        assert!(
            rows.next().await.expect("row fetch").is_none(),
            "no node_embeddings table on a vector-less store"
        );
    }

    /// Acceptance (c) edge: reaching an inherent vector method on an
    /// unconfigured store is a LOUD `VectorNotConfigured`, never a guessed
    /// width. (Through the capability probe this is unreachable — `vector()`
    /// returns `None` — but the inherent methods still guard.)
    #[tokio::test]
    async fn top_k_on_unconfigured_store_fails_loud() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        let k = NonZeroU32::new(1).unwrap();
        let err = storage.top_k(&[0.0_f32; 4], k, None).await.unwrap_err();
        assert!(matches!(err, StorageError::Backend(_)));
    }

    /// Acceptance (d): opening a database whose EXISTING `node_embeddings` table
    /// was built for a DIFFERENT width than this store is configured for fails
    /// LOUD on schema ensure (never a silent re-create / mixed-dimension index,
    /// SPEC §6.3.2.5).
    #[tokio::test]
    async fn preexisting_table_of_wrong_width_fails_loud_on_ensure() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        // A real `node_embeddings` table built at width 8 (as a prior open at a
        // different configured width would have left it).
        storage
            .conn
            .execute_batch(&vector_schema_sql(NonZeroU32::new(8).unwrap()))
            .await
            .expect("seed a width-8 node_embeddings table");
        // Now configure a DIFFERENT width and ensure — must reject.
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                err,
                LibsqlError::VectorDimMismatch {
                    existing: 8,
                    configured: 3
                }
            ),
            "wrong pre-existing width must fail loud, got {err:?}"
        );
    }

    /// Reconfiguring to a DIFFERENT width is a loud reject (the `F32_BLOB`
    /// width is fixed once set); the SAME width is idempotent `Ok`.
    #[tokio::test]
    async fn reconfigure_to_a_different_width_fails_loud() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("first configure");
        // Same width = idempotent Ok.
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("re-configure same width is idempotent");
        // Different width = loud.
        let err = storage
            .configure_embedding_dim(NonZeroU32::new(16).unwrap())
            .unwrap_err();
        assert!(matches!(
            err,
            LibsqlError::VectorDimReconfigured {
                existing: 8,
                requested: 16
            }
        ));
    }

    /// `parse_embedding_dim` extracts `n` from a real `F32_BLOB(n)` DDL and
    /// returns `None` when no width is present.
    #[test]
    fn parse_embedding_dim_reads_the_width() {
        assert_eq!(
            parse_embedding_dim("CREATE TABLE t (embedding F32_BLOB(1536) NOT NULL)"),
            Some(1536)
        );
        assert_eq!(parse_embedding_dim("CREATE TABLE t (x INTEGER)"), None);
    }

    /// SQL type names are case-insensitive: a LOWERCASE on-disk DDL
    /// (`f32_blob(16)` / `float32(16)`, as an externally-created or migrated
    /// table would carry) MUST still parse its width — otherwise acceptance (d)'s
    /// mixed-width guard silently bypasses (a `None` parse means the
    /// [`LibsqlError::VectorDimMismatch`] check never fires and a wrong-width
    /// index is silently reused).
    #[test]
    fn parse_embedding_dim_is_case_insensitive() {
        assert_eq!(
            parse_embedding_dim("create table t (embedding f32_blob(16) not null)"),
            Some(16),
            "lowercase f32_blob(n) must be dimension-checkable"
        );
        assert_eq!(
            parse_embedding_dim("CREATE TABLE t (embedding float32(768) NOT NULL)"),
            Some(768),
            "lowercase float32(n) alias must parse too"
        );
    }

    /// S3 regression: the parse targets the `embedding` COLUMN, not the first
    /// `F32_BLOB(` token anywhere. A drifted table with an AUXILIARY width-8
    /// vector column BEFORE a width-16 `embedding` must report `16` — the width
    /// the ANN index is physically built on — never the aux `8` (which would
    /// let a store configured at 8 silently pass over the wider real index).
    #[test]
    fn parse_embedding_dim_targets_the_embedding_column_not_the_first_vector_type() {
        assert_eq!(
            parse_embedding_dim(
                "CREATE TABLE node_embeddings (aux F32_BLOB(8), embedding F32_BLOB(16) NOT NULL)"
            ),
            Some(16),
            "must read the embedding column's 16, not the aux column's 8"
        );
    }

    /// S3 regression: the `_EMBEDDINGS` substring of the TABLE name
    /// `node_embeddings` is not the column — the identifier-boundary match skips
    /// it and reads the real `embedding` column width.
    #[test]
    fn parse_embedding_dim_ignores_the_table_name_substring() {
        assert_eq!(
            parse_embedding_dim(
                "CREATE TABLE node_embeddings (id TEXT, embedding F32_BLOB(32) NOT NULL)"
            ),
            Some(32)
        );
    }

    /// S3 regression: an `embedding` column that IS present but whose type is
    /// not a recognized/parseable vector width returns `None` — so the caller
    /// fails loud (present-but-unparseable), never silently treats it as absent.
    #[test]
    fn parse_embedding_dim_none_when_embedding_column_type_unparseable() {
        assert_eq!(
            parse_embedding_dim("CREATE TABLE node_embeddings (embedding F32_BLOB(nope) NOT NULL)"),
            None,
            "recognized vector type but non-numeric width = unparseable"
        );
        assert_eq!(
            parse_embedding_dim("CREATE TABLE node_embeddings (embedding BLOB NOT NULL)"),
            None,
            "embedding column present but non-vector type = unparseable"
        );
    }

    /// Acceptance (d) end-to-end with a LOWERCASE seed DDL: a pre-existing
    /// `node_embeddings` built via lowercase `f32_blob(8)` and a store configured
    /// at a DIFFERENT width still fails LOUD on ensure — proving the
    /// case-insensitive parse actually closes the silent-bypass (before the fix
    /// the lowercase width parsed `None`, the guard no-oped, and the width-3
    /// store silently `IF NOT EXISTS`-reused the width-8 index).
    #[tokio::test]
    async fn lowercase_preexisting_table_of_wrong_width_fails_loud_on_ensure() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS node_embeddings (
                     scope_kind TEXT NOT NULL,
                     artifact_id TEXT NOT NULL,
                     branch TEXT NOT NULL,
                     node_id TEXT NOT NULL,
                     embedding f32_blob(8) NOT NULL,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id)
                 );",
            )
            .await
            .expect("seed a lowercase width-8 node_embeddings table");
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                err,
                LibsqlError::VectorDimMismatch {
                    existing: 8,
                    configured: 3
                }
            ),
            "lowercase pre-existing width must still fail loud, got {err:?}"
        );
    }

    /// Item-3 footgun lock: configuring the width AFTER `ensure_schema` (which,
    /// being vector-less at that moment, created NO `node_embeddings` table)
    /// leaves [`Storage::vector`] truthfully advertising `Some` while the DDL is
    /// absent. A vector op must then fail LOUD with the TYPED, downcastable
    /// [`LibsqlError::VectorSchemaMissing`] — never libsql's opaque "no such
    /// table" wrapped in an untyped `Backend`.
    #[tokio::test]
    async fn configure_after_ensure_top_k_fails_typed_vector_schema_missing() {
        use hylla_storage::Storage;

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        // ensure_schema FIRST, while vector-less → no node_embeddings table.
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema (vector-less)");
        // configure AFTER → vector() now advertises Some, but the DDL never ran.
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).unwrap())
            .expect("configure after ensure");
        assert!(
            storage.vector().is_some(),
            "a configured store advertises the vector capability"
        );

        let k = NonZeroU32::new(1).unwrap();
        let err = storage
            .top_k(&[0.0_f32; TEST_DIM], k, None)
            .await
            .unwrap_err();
        let src = std::error::Error::source(&err).expect("Backend wraps a typed source");
        let libsql_err = src
            .downcast_ref::<LibsqlError>()
            .expect("Backend source downcasts to LibsqlError");
        assert!(
            matches!(libsql_err, LibsqlError::VectorSchemaMissing),
            "configure-after-ensure top_k must fail typed VectorSchemaMissing, got {libsql_err:?}"
        );
    }

    /// Item-3 footgun lock, write leg: `upsert_node_embedding` on a
    /// configure-after-ensure store fails with the TYPED
    /// [`LibsqlError::VectorSchemaMissing`] (it returns `LibsqlError` directly,
    /// so the variant is observed without a downcast).
    #[tokio::test]
    async fn configure_after_ensure_upsert_fails_typed_vector_schema_missing() {
        use hylla_storage::Storage;

        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        Storage::ensure_schema(&storage)
            .await
            .expect("ensure_schema (vector-less)");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).unwrap())
            .expect("configure after ensure");

        let artifact = ArtifactRef::new("github.com/hylla-io/vector-footgun", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();
        let err = storage
            .upsert_node_embedding(&scope, &id, &[0.0_f32; TEST_DIM])
            .await
            .unwrap_err();
        assert!(
            matches!(err, LibsqlError::VectorSchemaMissing),
            "configure-after-ensure upsert must fail typed VectorSchemaMissing, got {err:?}"
        );
    }

    /// Item-4 downcast lock: `top_k`'s dimension-mismatch reject maps to an
    /// opaque [`StorageError::Backend`], but its TYPED cause must survive —
    /// downcast the `Backend` source to [`LibsqlError::EmbeddingDimensionMismatch`]
    /// and assert `expected` equals the CONFIGURED width (never a fabricated or
    /// truncated value) and `actual` is what the caller supplied. Locks the port
    /// boundary so a scoped-recall regression that swaps the widths surfaces.
    #[tokio::test]
    async fn top_k_dimension_mismatch_downcasts_to_typed_cause() {
        let storage = store().await;
        let k = NonZeroU32::new(1).unwrap();
        let err = storage
            .top_k(&[0.0_f32; TEST_DIM + 2], k, None)
            .await
            .unwrap_err();
        let src = std::error::Error::source(&err).expect("Backend wraps a typed source");
        let libsql_err = src
            .downcast_ref::<LibsqlError>()
            .expect("Backend source downcasts to LibsqlError");
        assert!(
            matches!(
                libsql_err,
                LibsqlError::EmbeddingDimensionMismatch {
                    expected,
                    actual,
                } if *expected == TEST_DIM && *actual == TEST_DIM + 2
            ),
            "expected must equal the configured width and actual the supplied len, got {libsql_err:?}"
        );
    }

    /// Item-4 downcast lock, write leg: `upsert_node_embedding` returns
    /// `LibsqlError` directly, so its dimension-mismatch cause is observed
    /// without a downcast — `expected` == the CONFIGURED width, `actual` == the
    /// supplied length.
    #[tokio::test]
    async fn upsert_dimension_mismatch_carries_configured_expected() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-mismatch", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();
        let err = storage
            .upsert_node_embedding(&scope, &id, &[0.0_f32; TEST_DIM + 3])
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                LibsqlError::EmbeddingDimensionMismatch {
                    expected,
                    actual,
                } if expected == TEST_DIM && actual == TEST_DIM + 3
            ),
            "upsert mismatch must carry the configured expected width, got {err:?}"
        );
    }

    /// S3 end-to-end: a pre-existing `node_embeddings` with an AUXILIARY width-8
    /// vector column ahead of a width-16 `embedding` column, opened by a store
    /// configured at 8. A first-vector-type-anywhere parser would read the aux
    /// `8`, MATCH the configured width, and silently reuse the width-16 index
    /// (mixed-dimension corruption). The column-scoped parse must instead
    /// compare the real `embedding` width (16) and fail LOUD.
    #[tokio::test]
    async fn preexisting_aux_column_before_embedding_uses_embedding_width_on_ensure() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE node_embeddings (
                     aux F32_BLOB(8),
                     scope_kind TEXT NOT NULL,
                     artifact_id TEXT NOT NULL,
                     branch TEXT NOT NULL,
                     node_id TEXT NOT NULL,
                     embedding F32_BLOB(16) NOT NULL,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id)
                 );",
            )
            .await
            .expect("seed a drifted aux-column-first table");
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                err,
                LibsqlError::VectorDimMismatch {
                    existing: 16,
                    configured: 8
                }
            ),
            "must compare the EMBEDDING column width (16), not the aux column (8), got {err:?}"
        );
    }

    /// S3 end-to-end: a PHYSICALLY-PRESENT `node_embeddings` whose `embedding`
    /// column carries no parseable vector width. Treating it as "absent" would
    /// silently `CREATE TABLE IF NOT EXISTS`-reuse it under the configured width
    /// (the drift bypass). It must fail LOUD with the typed
    /// [`LibsqlError::VectorSchemaUnparseable`], never be treated as absent.
    #[tokio::test]
    async fn preexisting_table_with_unparseable_embedding_width_fails_loud_not_absent() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE node_embeddings (node_id TEXT PRIMARY KEY, embedding BLOB NOT NULL);",
            )
            .await
            .expect("seed a present-but-unparseable table");
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(err, LibsqlError::VectorSchemaUnparseable { .. }),
            "present-but-unparseable table must fail loud, never be treated as absent, got {err:?}"
        );
    }

    /// S2 race close (manual ordering): two handles opened on the SAME db file,
    /// configured at DIFFERENT widths, BOTH observe the table absent — the exact
    /// window the non-atomic check→create race opens. The winner (A) creates at
    /// width 8; the loser (B), having already passed its absent pre-check, runs
    /// its own `CREATE TABLE IF NOT EXISTS` (silently no-ops) and then the
    /// race-closing RE-CHECK, which must catch it is sharing A's width-8 table
    /// and fail LOUD rather than advertise width 16 over it. Exactly one width
    /// survives.
    #[tokio::test]
    async fn racing_handles_both_observing_absent_only_one_width_survives() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("race.db");
        let a = LibsqlStorage::open_local(&path).await.expect("open a");
        let b = LibsqlStorage::open_local(&path).await.expect("open b");
        a.configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure a @ 8");
        b.configure_embedding_dim(NonZeroU32::new(16).unwrap())
            .expect("configure b @ 16");

        // Both handles run their pre-check and observe the table ABSENT.
        assert!(
            a.existing_embedding_dim()
                .await
                .expect("a pre-check")
                .is_none(),
            "a observes absent"
        );
        assert!(
            b.existing_embedding_dim()
                .await
                .expect("b pre-check")
                .is_none(),
            "b observes absent"
        );

        // A wins the CREATE race at width 8.
        a.conn
            .execute_batch(&vector_schema_sql(NonZeroU32::new(8).unwrap()))
            .await
            .expect("a creates the width-8 table");

        // B, having ALREADY passed its absent pre-check, runs its own create
        // (silently no-ops — the table exists) then the race-closing RE-CHECK.
        b.conn
            .execute_batch(&vector_schema_sql(NonZeroU32::new(16).unwrap()))
            .await
            .expect("b's create-if-not-exists no-ops over a's table");
        let err = b.verify_on_disk_width(16).await.unwrap_err();
        assert!(
            matches!(
                err,
                LibsqlError::VectorDimMismatch {
                    existing: 8,
                    configured: 16
                }
            ),
            "the create-race loser must fail loud on the re-check, got {err:?}"
        );

        // The winner's own re-check passes — exactly one width survives.
        a.verify_on_disk_width(8)
            .await
            .expect("winner's re-check passes");
    }

    /// S2 companion: a second handle running a FULL `ensure_vector_schema` at a
    /// different width over a shared file (the winner already created its table)
    /// fails LOUD via the pre-check. Locks the invariant end-to-end, whichever
    /// half (pre-check or race-close re-check) catches the drift.
    #[tokio::test]
    async fn second_full_ensure_at_different_width_fails_loud_on_shared_file() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("shared.db");
        let a = LibsqlStorage::open_local(&path).await.expect("open a");
        let b = LibsqlStorage::open_local(&path).await.expect("open b");
        a.configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure a @ 8");
        b.configure_embedding_dim(NonZeroU32::new(16).unwrap())
            .expect("configure b @ 16");

        a.ensure_vector_schema().await.expect("a wins, creates @ 8");
        let err = b.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                err,
                LibsqlError::VectorDimMismatch {
                    existing: 8,
                    configured: 16
                }
            ),
            "a second ensure at a different width must fail loud, got {err:?}"
        );
    }
}
