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
//! node it belongs to. The ANN query is approximate and held off the default
//! path; [`VectorIndex::top_k`] is an exact `vector_distance_cos` scan.
//!
//! `node_embeddings` is deliberately a standalone table (not a column added
//! to `nodes`, which lives in `crate::schema` — out of this unit's file
//! scope): no unit before this one populates it, and none of this crate's
//! *write* path (`crate::apply`) is in scope here either, so `top_k` on a
//! fresh store legitimately answers "zero neighbors" — the storage contract
//! suite's own doc comment confirms this is a capability smoke check, not an
//! accuracy check ("out of scope for this generic port-level suite").
//! Wiring embedding writes through `apply`/the LLM seam is later work.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use async_trait::async_trait;
use hylla_model::node::EmbeddingEligibility;
use hylla_model::{
    AnnIndexParams, EmbeddingFacet, Locator, NodeCore, NodeId, Scope, SearchHit, Snapshot,
    VectorSearchMode,
};
use hylla_storage::{
    CasDriftCause, EmbeddingApplyReport, EmbeddingOutcome, EmbeddingWrite, StorageError,
    VectorIndex,
};
use libsql::{Row, Transaction, TransactionBehavior, Value};

use crate::search::parse_node_id;
use crate::{
    LibsqlError, LibsqlStorage, VectorIndexDeclaration,
    artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint},
    scope_columns,
};

/// Renders the `node_embeddings` table + `libsql_vector_idx` ANN index DDL for
/// a CONFIGURED width `dim`.
///
/// `F32_BLOB(n)`/`libsql_vector_idx` require a single fixed `n` at table
/// creation — that `n` is a PARAMETER supplied via
/// [`LibsqlStorage::configure_embedding_dim`] (dim-as-parameter ruling
/// DL-88/89), never a hardcoded constant. `dim` is a `NonZeroU32` (`> 0` by
/// type) rendered directly into the DDL, so no SQL-injection surface exists
/// (an integer literal, not caller text).
///
/// WG6 version window: `version_start` (NOT NULL, in the PK) + nullable
/// `version_end` mirror the `nodes`-table half-open window semantics
/// (`crate::schema`, `version_end IS NULL` = open at HEAD). `version_start` is
/// in the PK so re-embedding at a LATER snapshot can CLOSE the prior row and
/// OPEN a new one WITHOUT clobbering history (a second embedding for the same
/// identity leaves BOTH rows physically present) — exactly the `nodes`
/// composite-PK time-travel idiom. `top_k` then filters `version_end IS NULL`
/// so a stale-window vector never surfaces at HEAD. Embeddings stamp SNAPSHOT
/// windows (ingest-count bands); the `version_*` column NAMES keep the Phase A
/// legacy naming shared with `nodes`/`edges`.
///
/// `facet` is in the key so one node holds a content AND a summary window,
/// each advancing on its own. It carries no DEFAULT: a writer that forgets to
/// name the facet is refused, never silently filed as content.
fn vector_schema_sql(dim: NonZeroU32) -> String {
    format!(
        r#"
CREATE TABLE IF NOT EXISTS node_embeddings (
{columns}
);
"#,
        columns = faceted_columns_sql(dim)
    )
}

/// Name of the ANN index; `vector_top_k` addresses it by this string.
const ANN_INDEX: &str = "node_embeddings_vec_idx";

/// The ANN index DDL for a declaration, byte-identical to what `sqlite_master`
/// stores for it, so a stored index built under other parameters is detected
/// by comparing text.
///
/// `metric=cosine` is spelled out because both search paths score with
/// `vector_distance_cos`; an index walking another metric would rank
/// differently from the distances reported for its hits. Every value renders
/// from a typed number or a closed enum, so no caller text reaches the DDL.
fn ann_index_sql(params: &AnnIndexParams) -> String {
    format!(
        "CREATE INDEX {ANN_INDEX} ON node_embeddings (libsql_vector_idx(embedding, \
         'metric=cosine', 'search_l={}', 'insert_l={}', 'max_neighbors={}', 'alpha={}', \
         'compress_neighbors={}'))",
        params.search_l(),
        params.insert_l(),
        params.max_neighbors(),
        params.alpha(),
        params.compress_neighbors().as_str(),
    )
}

/// The stored DDL of the ANN index, or `None` when there is none. Takes a
/// connection so a table rebuild can read it inside its own transaction and
/// restore exactly the index the dropped table carried.
async fn stored_ann_index_sql(conn: &libsql::Connection) -> Result<Option<String>, LibsqlError> {
    let mut rows = conn
        .query(
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [ANN_INDEX],
        )
        .await?;
    match rows.next().await? {
        Some(row) => Ok(Some(row.get(0)?)),
        None => Ok(None),
    }
}

/// Column list + key of the faceted table, shared by the fresh create and the
/// facet migration so the two shapes cannot drift.
fn faceted_columns_sql(dim: NonZeroU32) -> String {
    format!(
        "    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    facet TEXT NOT NULL CHECK (facet IN ('{content}', '{summary}')),
    embedding F32_BLOB({dim}) NOT NULL,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, facet, version_start)",
        content = EmbeddingFacet::Content.as_str(),
        summary = EmbeddingFacet::Summary.as_str(),
    )
}

/// Where the on-disk table stands relative to the faceted key.
#[derive(Debug, PartialEq, Eq)]
enum FacetShape {
    /// No `facet` column: every row predates facets.
    Missing,
    /// `facet` present and in the primary key.
    Keyed,
    /// `facet` present but outside the primary key.
    OutsideKey,
}

fn classify_facet(columns: &[(String, i64)]) -> FacetShape {
    match columns.iter().find(|(name, _)| name == "facet") {
        None => FacetShape::Missing,
        Some((_, pk)) if *pk > 0 => FacetShape::Keyed,
        Some(_) => FacetShape::OutsideKey,
    }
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

/// The WG6 version-window shape of an on-disk `node_embeddings` table, as
/// classified from its `pragma_table_info` columns.
///
/// The migration completeness probe MUST distinguish the FULL WG6 shape from a
/// merely-`version_start`-present one: accepting a partial table (the old probe)
/// let `top_k` / the superseding upsert reference a missing `version_end` at
/// RUNTIME. Every non-fresh, non-fully-versioned table is either migratable
/// (clean pre-WG6) or a fail-loud drift.
#[derive(Debug, PartialEq, Eq)]
enum Wg6Shape {
    /// No `node_embeddings` table (empty `pragma_table_info`).
    Absent,
    /// Clean pre-WG6: neither `version_start` nor `version_end` present — a
    /// well-formed identity-only-PK table the migration rebuilds.
    PreWg6,
    /// Full WG6 shape: `version_start` present AND IN the PK, `version_end`
    /// present — reusable as-is.
    Versioned,
    /// SOME but not ALL of the WG6 shape — a drifted/partial migration that
    /// fails LOUD rather than be accepted-then-fail-at-runtime.
    Partial {
        /// Which pieces of the full WG6 shape are missing.
        missing: String,
    },
}

/// Classifies the WG6 shape from `(column_name, pk_position)` rows
/// (`pragma_table_info`'s `name` + `pk`; `pk > 0` = the column's 1-based
/// position in the PRIMARY KEY, `0` = not in the PK).
///
/// Full WG6 requires `version_start` present AND in the PK (so a re-embed opens
/// a SECOND row for one identity without a clobber — the composite-PK time-travel
/// idiom) AND a nullable `version_end`. Any strict subset = `Partial`, naming
/// exactly what is missing. No WG6 columns at all = `PreWg6` (migratable). No
/// columns at all = `Absent`.
fn classify_wg6(columns: &[(String, i64)]) -> Wg6Shape {
    if columns.is_empty() {
        return Wg6Shape::Absent;
    }
    let mut has_start = false;
    let mut start_in_pk = false;
    let mut has_end = false;
    for (name, pk) in columns {
        match name.as_str() {
            "version_start" => {
                has_start = true;
                start_in_pk = *pk > 0;
            }
            "version_end" => has_end = true,
            _ => {}
        }
    }
    if !has_start && !has_end {
        return Wg6Shape::PreWg6;
    }
    if has_start && start_in_pk && has_end {
        return Wg6Shape::Versioned;
    }
    let mut missing = Vec::new();
    if !has_start {
        missing.push("version_start column");
    } else if !start_in_pk {
        missing.push("version_start in PRIMARY KEY");
    }
    if !has_end {
        missing.push("version_end column");
    }
    Wg6Shape::Partial {
        missing: missing.join(", "),
    }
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
        let _write_guard = self.lock_write().await;
        self.ensure_vector_schema_ungated().await
    }

    /// Vector-schema body for an outer writer that already owns `write_gate`.
    pub(crate) async fn ensure_vector_schema_ungated(&self) -> Result<(), LibsqlError> {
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

        // WG6 MIGRATION: a table shaped BEFORE the version-window columns existed
        // is rebuilt to the versioned schema. Runs AFTER the width pre-check (so a
        // wrong-width table never gets migrated) and BEFORE the create batch (so
        // the `CREATE TABLE IF NOT EXISTS` no-ops over the already-versioned table
        // a migration produced). No-op on a fresh store (table absent — the create
        // batch builds the versioned shape directly) or an already-versioned one.
        self.migrate_embeddings_version_columns(dim).await?;
        self.migrate_embeddings_facet_column(dim).await?;

        self.conn.execute_batch(&vector_schema_sql(dim)).await?;

        // RE-CHECK (race close): if a concurrently-opened handle created the
        // table at ITS width between our absent pre-check and here, our
        // `CREATE TABLE IF NOT EXISTS` silently no-opped — verify the width we
        // actually ended up sharing and fail loud on drift.
        self.verify_on_disk_width(configured).await?;
        self.converge_ann_index().await
    }

    /// Brings the ANN index to this handle's declaration.
    ///
    /// Exact drops an existing index, because libsql would otherwise keep
    /// maintaining it on every embedding write for no reader. Approximate
    /// builds the declared index over every stored vector, and replaces one
    /// built under other parameters rather than serve it. Undeclared leaves
    /// the corpus as found. Probe and change share one `IMMEDIATE`
    /// transaction, so a racing handle sees the finished index.
    async fn converge_ann_index(&self) -> Result<(), LibsqlError> {
        let Some(declared) = self.vector_index() else {
            return Ok(());
        };
        let wanted = match declared {
            VectorIndexDeclaration::Exact => None,
            VectorIndexDeclaration::Approximate(params) => Some(ann_index_sql(&params)),
        };
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;
        let stored = stored_ann_index_sql(&tx).await?;
        if stored == wanted {
            tx.rollback().await?;
            return Ok(());
        }
        if stored.is_some() {
            tx.execute(&format!("DROP INDEX {ANN_INDEX}"), ()).await?;
        }
        if let Some(ddl) = wanted {
            tx.execute(&ddl, ()).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Whether the ANN index exists, for the approximate search guard.
    async fn ann_index_present(&self) -> Result<bool, LibsqlError> {
        Ok(stored_ann_index_sql(&self.conn).await?.is_some())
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

    /// Migrates a PRE-WG6 `node_embeddings` table (one that predates the
    /// version-window columns) to the versioned schema, backfilling every
    /// embedding to committed band 1 open at HEAD.
    ///
    /// WHY A REBUILD, not `ALTER TABLE`: SQLite cannot add a column to an
    /// existing PRIMARY KEY, and WG6 needs `version_start` IN the PK (so a
    /// re-embed can open a second row for one identity without a clobber). The
    /// only path is the classic create-new / copy / drop / rename dance, wrapped
    /// in ONE `execute_transactional_batch` — a REAL `BEGIN`/`COMMIT` txn — so it
    /// is all-or-nothing: a crash (or mid-batch failure) between the `DROP` and
    /// the `RENAME` rolls back to the pre-WG6 table, never leaving an empty
    /// migrated table (silent embedding loss) or a stranded `_wg6` scratch table
    /// (retries failing `table exists`). NOTE: plain `execute_batch` autocommits
    /// per statement (no atomicity) — never sufficient here. The `DROP TABLE`
    /// cascades the old ANN index (and its DiskANN shadow tables); an index the
    /// table carried is re-created from its own stored DDL, so its declared
    /// parameters survive the rebuild — a live probe (`vector::tests`)
    /// confirmed libsql survives this DDL sequence inside a transaction.
    ///
    /// BACKFILL SNAPSHOT = `committed(1)` (band 1, open at HEAD): a truthful
    /// committed band for embeddings that predate snapshot stamping, chosen so
    /// EVERY pre-existing embedding stays `version_end IS NULL` and thus visible
    /// to `top_k` — zero loss, never a silent drop.
    ///
    /// IDEMPOTENT: a no-op when the table is absent (fresh store) or already
    /// carries `version_start` (already migrated). FAIL-LOUD on an impossible
    /// backfill (drifted duplicate identities, see
    /// [`LibsqlError::VectorMigrationBackfillConflict`]).
    ///
    /// # Errors
    /// - [`LibsqlError::VectorMigrationBackfillConflict`] if duplicate identities
    ///   would collide on the backfill snapshot (foreign/drifted table).
    /// - [`LibsqlError::Backend`] if the `committed(1)` derivation overflows
    ///   (unreachable — band 1) or the underlying query /
    ///   `execute_transactional_batch` fails (whole txn rolled back).
    async fn migrate_embeddings_version_columns(&self, dim: NonZeroU32) -> Result<(), LibsqlError> {
        // Cheap fast-path: a truly-absent table needs no write lock at all. This
        // is only a HINT — the authoritative shape re-probe runs INSIDE the write
        // txn below, closing the two-handle race (a handle that observes "absent"
        // or "pre-WG6" here, yields, and another handle migrates + writes a v2
        // embedding, must NOT then rebuild the now-versioned table and regress it).
        if !self.vector_table_present().await? {
            return Ok(());
        }

        // IMMEDIATE txn: acquires the write lock at BEGIN, so a second handle
        // racing this same migration BLOCKS here until we commit, then re-probes
        // the now-versioned table and no-ops. Probe + rebuild are therefore atomic
        // w.r.t. other handles — INVARIANT: a migration never destroys or regresses
        // a row written by an already-completed WG6 migration.
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;

        // Re-probe the FULL WG6 shape INSIDE the txn (V1 completeness + V2 race
        // close). `pragma_table_info` yields one row per column; `pk > 0` = the
        // column's position in the PRIMARY KEY.
        let columns: Vec<(String, i64)> = {
            let mut rows = tx
                .query(
                    "SELECT name, pk FROM pragma_table_info('node_embeddings')",
                    (),
                )
                .await?;
            let mut out = Vec::new();
            while let Some(row) = rows.next().await? {
                out.push((row.get(0)?, row.get(1)?));
            }
            out
        };
        match classify_wg6(&columns) {
            // Raced away to absent, or another handle already migrated: nothing to
            // do. Rollback releases the write lock (we wrote nothing).
            Wg6Shape::Absent | Wg6Shape::Versioned => {
                tx.rollback().await?;
                return Ok(());
            }
            // Partial/drifted shape: fail LOUD rather than accept-then-fail at
            // runtime (V1). Rollback first — zero writes.
            Wg6Shape::Partial { missing } => {
                tx.rollback().await?;
                return Err(LibsqlError::VectorSchemaPartialWg6 { missing });
            }
            // Clean pre-WG6 table ⇒ migrate below.
            Wg6Shape::PreWg6 => {}
        }

        // Fail-loud on an impossible backfill: a well-formed pre-WG6 table's PK
        // (identity-only) forbids duplicate identities, so the single backfill
        // snapshot collapses onto them INJECTIVELY. A drifted/foreign table with
        // duplicate identities cannot backfill without losing an embedding (both
        // would map to the same new PK) — reject rather than silently drop one.
        // Counted INSIDE the txn against the same locked snapshot the rebuild reads.
        let duplicates: i64 = {
            let mut rows = tx
                .query(
                    "SELECT COUNT(*) FROM (
                         SELECT 1 FROM node_embeddings
                         GROUP BY scope_kind, artifact_id, branch, node_id
                         HAVING COUNT(*) > 1
                     )",
                    (),
                )
                .await?;
            match rows.next().await? {
                Some(row) => row.get(0)?,
                None => 0,
            }
        };
        if duplicates > 0 {
            tx.rollback().await?;
            return Err(LibsqlError::VectorMigrationBackfillConflict {
                duplicates: usize::try_from(duplicates).unwrap_or(usize::MAX),
            });
        }

        // `committed(1)` = `1 * SCALE`, provably overflow-free (band 1) — the
        // `expect` asserts that invariant, never a reachable runtime failure.
        let backfill = Snapshot::committed(1)
            .expect("committed band 1 never overflows i64")
            .value();
        let ann_index = stored_ann_index_sql(&tx).await?;
        // Rebuild statement-by-statement on the SAME txn (all-or-nothing at
        // `commit`). `dim`/`backfill` render as integer literals (both non-caller
        // values), so no injection surface. A live probe (`vector::tests`) confirms
        // libsql survives this DROP/RENAME/CREATE-INDEX DDL sequence inside a txn.
        tx.execute(
            &format!(
                r#"CREATE TABLE node_embeddings_wg6 (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    embedding F32_BLOB({dim}) NOT NULL,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
)"#
            ),
            (),
        )
        .await?;
        tx.execute(
            &format!(
                "INSERT INTO node_embeddings_wg6
                    (scope_kind, artifact_id, branch, node_id, embedding, version_start, version_end)
                 SELECT scope_kind, artifact_id, branch, node_id, embedding, {backfill}, NULL
                 FROM node_embeddings"
            ),
            (),
        )
        .await?;
        tx.execute("DROP TABLE node_embeddings", ()).await?;
        tx.execute(
            "ALTER TABLE node_embeddings_wg6 RENAME TO node_embeddings",
            (),
        )
        .await?;
        if let Some(ddl) = ann_index {
            tx.execute(&ddl, ()).await?;
        }
        // Commit atomically: a crash before this point rolls back to the pre-WG6
        // table (zero embedding loss, no stranded `_wg6` scratch table).
        tx.commit().await?;
        Ok(())
    }

    /// Rebuilds a versioned table that predates facets into the faceted key,
    /// tagging every existing row `content`.
    ///
    /// `content` is the truth, not a default: the only production writer
    /// before facets was ingest's content embedding, which embeds the node's
    /// own content or its locator bytes; no route embedded a summary. The old
    /// key is a strict prefix of the new one, so the copy cannot collide.
    ///
    /// A rebuild for the same reason as the WG6 one: SQLite cannot add a column
    /// to a primary key. Probe and rebuild share one `IMMEDIATE` transaction,
    /// so a racing handle re-probes the finished table and no-ops.
    ///
    /// # Errors
    /// [`LibsqlError::VectorSchemaFacetOutsideKey`] for a `facet` column outside
    /// the key; [`LibsqlError::VectorSchemaPartialWg6`] if the table is not
    /// fully versioned when this runs; [`LibsqlError::Backend`] otherwise, with
    /// the whole transaction rolled back.
    async fn migrate_embeddings_facet_column(&self, dim: NonZeroU32) -> Result<(), LibsqlError> {
        if !self.vector_table_present().await? {
            return Ok(());
        }
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;
        let columns: Vec<(String, i64)> = {
            let mut rows = tx
                .query(
                    "SELECT name, pk FROM pragma_table_info('node_embeddings')",
                    (),
                )
                .await?;
            let mut out = Vec::new();
            while let Some(row) = rows.next().await? {
                out.push((row.get(0)?, row.get(1)?));
            }
            out
        };
        match (classify_wg6(&columns), classify_facet(&columns)) {
            (Wg6Shape::Absent, _) | (_, FacetShape::Keyed) => {
                tx.rollback().await?;
                return Ok(());
            }
            (_, FacetShape::OutsideKey) => {
                tx.rollback().await?;
                return Err(LibsqlError::VectorSchemaFacetOutsideKey);
            }
            (Wg6Shape::Versioned, FacetShape::Missing) => {}
            (Wg6Shape::PreWg6, FacetShape::Missing) => {
                tx.rollback().await?;
                return Err(LibsqlError::VectorSchemaPartialWg6 {
                    missing: "version_start column, version_end column".to_string(),
                });
            }
            (Wg6Shape::Partial { missing }, FacetShape::Missing) => {
                tx.rollback().await?;
                return Err(LibsqlError::VectorSchemaPartialWg6 { missing });
            }
        }

        let ann_index = stored_ann_index_sql(&tx).await?;
        tx.execute(
            &format!(
                "CREATE TABLE node_embeddings_faceted (\n{}\n)",
                faceted_columns_sql(dim)
            ),
            (),
        )
        .await?;
        tx.execute(
            "INSERT INTO node_embeddings_faceted
                (scope_kind, artifact_id, branch, node_id, facet, embedding,
                 version_start, version_end)
             SELECT scope_kind, artifact_id, branch, node_id, ?1, embedding,
                    version_start, version_end
             FROM node_embeddings",
            [EmbeddingFacet::Content.as_str()],
        )
        .await?;
        tx.execute("DROP TABLE node_embeddings", ()).await?;
        tx.execute(
            "ALTER TABLE node_embeddings_faceted RENAME TO node_embeddings",
            (),
        )
        .await?;
        if let Some(ddl) = ann_index {
            tx.execute(&ddl, ()).await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Classifies the on-disk `node_embeddings` table's [`Wg6Shape`] from
    /// `pragma_table_info`. Backs the migration's completeness decision and the
    /// race/partial-shape tests.
    ///
    /// # Errors
    /// [`LibsqlError::Backend`] if the `pragma_table_info` query fails.
    #[cfg(test)]
    async fn embeddings_wg6_shape(&self) -> Result<Wg6Shape, LibsqlError> {
        let mut rows = self
            .conn
            .query(
                "SELECT name, pk FROM pragma_table_info('node_embeddings')",
                (),
            )
            .await?;
        let mut columns = Vec::new();
        while let Some(row) = rows.next().await? {
            columns.push((row.get(0)?, row.get(1)?));
        }
        Ok(classify_wg6(&columns))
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

/// Closes durable embedding windows for structurally retired nodes inside the
/// caller's ordinary/candidate or committed Structural-CAS transaction.
///
/// Physical table existence is probed through `tx`, independent of this
/// handle's configured vector capability: an unconfigured handle must still
/// retire history created by another configured handle. An absent table is a
/// valid vectorless store and is a no-op. For each identity and facet, exactly
/// zero or one open row is valid, and every facet retires: an earlier row
/// closes at the structural snapshot, a
/// same-start row is deleted instead of creating a zero-width window, and a
/// future or duplicate open row fails loud so the caller rolls back the whole
/// structural transaction.
pub(crate) async fn close_retired_embedding_windows(
    tx: &Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    retired: &[crate::apply::RetiredNodeEmbeddingWindow],
) -> Result<(), LibsqlError> {
    if retired.is_empty() {
        return Ok(());
    }

    if !node_embeddings_table_present(tx).await? {
        return Ok(());
    }

    for retirement in retired {
        if !is_embedding_committed_snapshot(retirement.close_at) {
            return Err(LibsqlError::CasDrift {
                id: retirement.node_id.clone(),
                cause: CasDriftCause::MalformedIntent,
                detail: "structural embedding retirement carries a negative or GDD working-band close snapshot"
                    .to_string(),
            });
        }

        // Every facet retires with the node: a vector outliving its node is the
        // leak this close exists to prevent, whichever facet it is.
        let mut open: BTreeMap<EmbeddingFacet, i64> = BTreeMap::new();
        {
            let mut rows = tx
                .query(
                    "SELECT facet, version_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND version_end IS NULL",
                    (scope_kind, artifact_id, branch, retirement.node_id.as_str()),
                )
                .await?;
            while let Some(row) = rows.next().await? {
                let facet = parse_facet(&row.get::<String>(0)?)?;
                if open.insert(facet, row.get::<i64>(1)?).is_some() {
                    return Err(LibsqlError::CasDrift {
                        id: retirement.node_id.clone(),
                        cause: CasDriftCause::CorruptHistory,
                        detail: format!(
                            "structurally retired node has multiple open embedding rows for facet {}",
                            facet.as_str()
                        ),
                    });
                }
            }
        }

        let close_at = retirement.close_at.value();
        for (facet, open_start) in open {
            if open_start > close_at {
                return Err(LibsqlError::CasDrift {
                    id: retirement.node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: format!(
                        "structurally retired node has future open embedding row at {open_start}, after close snapshot {close_at}"
                    ),
                });
            }

            let changed = if open_start == close_at {
                tx.execute(
                    "DELETE FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND facet = ?5 AND version_start = ?6
                       AND version_end IS NULL",
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        retirement.node_id.as_str(),
                        facet.as_str(),
                        open_start,
                    ),
                )
                .await?
            } else {
                tx.execute(
                    "UPDATE node_embeddings SET version_end = ?7
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND facet = ?5 AND version_start = ?6
                       AND version_end IS NULL",
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        retirement.node_id.as_str(),
                        facet.as_str(),
                        open_start,
                        close_at,
                    ),
                )
                .await?
            };
            if changed != 1 {
                return Err(LibsqlError::CasDrift {
                    id: retirement.node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: "structurally retired embedding row changed during close".to_string(),
                });
            }
        }
    }
    Ok(())
}

/// Decodes a stored facet; an unknown spelling is corruption, surfaced rather
/// than coerced to a facet it was never written as.
fn parse_facet(raw: &str) -> Result<EmbeddingFacet, LibsqlError> {
    EmbeddingFacet::parse(raw)
        .ok_or_else(|| LibsqlError::CorruptRow(format!("unknown embedding facet {raw:?}")))
}

/// Whether the physical vector table exists, probed through `tx` rather than
/// through a handle's configured capability: an unconfigured handle must still
/// maintain history another configured handle created, and an absent table is a
/// valid vector-less store rather than a backend error.
async fn node_embeddings_table_present(tx: &Transaction) -> Result<bool, LibsqlError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM sqlite_master
             WHERE type = 'table' AND name = 'node_embeddings'",
            (),
        )
        .await?;
    let present = rows.next().await?.is_some();
    Ok(present)
}

/// One open `node_embeddings` row paired with the node window that BOUNDS it —
/// the generation the embedding belongs to.
///
/// The window containing an embedding's start snapshot must be UNIQUE, and
/// [`open_embedding_windows_with_bounding_node`] refuses rather than assumes it:
/// the `nodes` primary key forbids duplicate STARTS, not overlapping WINDOWS.
/// Any value reduced over the identity's whole history is wrong for every
/// generation but the last, which is how a stale embedding stays valid across a
/// reopened identity.
struct BoundedEmbeddingWindow {
    node_id: NodeId,
    facet: EmbeddingFacet,
    version_start: i64,
    /// `false` when NO node window contains this row's start snapshot. The
    /// vector schema carries no foreign key, so an unparented row is reachable
    /// — and dropping it silently leaves it open at HEAD forever.
    bounded: bool,
    /// The bounding window's start, `None` when unbounded. Carried so a
    /// multi-window refusal can NAME the conflicting windows.
    node_open: Option<i64>,
    /// The bounding window's endpoint, `None` while that window is still open:
    /// then this embedding IS the live generation and is not an orphan.
    node_close: Option<i64>,
}

/// THE orphan query, in one place: every open `node_embeddings` row in the
/// scope triple, correlated to the single node window containing its start.
///
/// Stated over the TABLE, never over a caller-supplied identity list, so a
/// write route nobody has written yet is covered without editing this query.
/// Carries no row bound: a bounded read would make the sweep and its
/// verification agree on a lie above the bound. Carries no aggregate either:
/// one-to-one is ENFORCED here, so no set reaches the caller for a wrong
/// element to be picked from.
///
/// The join is one-to-one only while node windows for one identity are
/// non-overlapping, and the `nodes` primary key does not give that: it forbids
/// duplicate STARTS. So an embedding matching MORE THAN ONE window is refused
/// LOUD, naming both — picking among the duplicates would classify one row as
/// both live and retired and commit the result silently, and no selection rule
/// can be right when the windows themselves are corrupt.
///
/// A NEGATIVE `version_end` does not terminate a window, because it is not a
/// valid endpoint; it is corruption, surfaced to the caller instead of making
/// the embedding look unparented.
///
/// # Errors
/// [`LibsqlError::Backend`] on a libsql read failure; [`LibsqlError::CorruptRow`]
/// if a stored `node_id` is unparseable; [`LibsqlError::CasDrift`] when
/// overlapping node windows multiply one embedding.
async fn open_embedding_windows_with_bounding_node(
    tx: &Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
) -> Result<Vec<BoundedEmbeddingWindow>, LibsqlError> {
    if !node_embeddings_table_present(tx).await? {
        return Ok(Vec::new());
    }

    let mut rows = tx
        .query(
            "SELECT e.node_id, e.version_start, n.node_id IS NOT NULL,
                    n.version_start, n.version_end, e.facet
             FROM node_embeddings AS e
             LEFT JOIN nodes AS n
               ON n.scope_kind = e.scope_kind
              AND n.artifact_id = e.artifact_id
              AND n.branch = e.branch
              AND n.node_id = e.node_id
              AND n.version_start <= e.version_start
              AND (n.version_end IS NULL
                   OR n.version_end < 0
                   OR e.version_start < n.version_end)
             WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3
               AND e.version_end IS NULL
             ORDER BY e.node_id, e.facet, e.version_start, n.version_start",
            (scope_kind, artifact_id, branch),
        )
        .await?;
    let mut bounded: Vec<BoundedEmbeddingWindow> = Vec::new();
    // Keyed on the embedding row's identity, NOT on adjacency: a comparison
    // against the previous row only sees duplicates the row order happens to
    // place together, so it would miss two multiplied embeddings whose matches
    // interleave. Scoped to THIS embedding's start — an identity holding several
    // windows is the ordinary multi-generation case and stays legal.
    let mut seen: BTreeMap<(NodeId, EmbeddingFacet, i64), usize> = BTreeMap::new();
    while let Some(row) = rows.next().await? {
        let candidate = BoundedEmbeddingWindow {
            node_id: parse_node_id(&row.get::<String>(0)?)?,
            facet: parse_facet(&row.get::<String>(5)?)?,
            version_start: row.get::<i64>(1)?,
            bounded: row.get::<i64>(2)? != 0,
            node_open: row.get::<Option<i64>>(3)?,
            node_close: row.get::<Option<i64>>(4)?,
        };
        let key = (
            candidate.node_id.clone(),
            candidate.facet,
            candidate.version_start,
        );
        if let Some(prior) = seen.get(&key).map(|index| &bounded[*index]) {
            return Err(LibsqlError::CasDrift {
                id: candidate.node_id.clone(),
                cause: CasDriftCause::CorruptHistory,
                detail: format!(
                    "open embedding row at {} lies inside more than one node window: {} and {}",
                    candidate.version_start,
                    describe_node_window(prior),
                    describe_node_window(&candidate)
                ),
            });
        }
        seen.insert(key, bounded.len());
        bounded.push(candidate);
    }
    Ok(bounded)
}

/// Half-open `[start,end)` rendering of a bounding node window for a refusal
/// message, `HEAD` for the open end. Only ever reached on a bounded row, so an
/// absent start would itself be the corruption and is rendered rather than
/// coerced.
fn describe_node_window(window: &BoundedEmbeddingWindow) -> String {
    let start = window
        .node_open
        .map_or_else(|| "?".to_string(), |value| value.to_string());
    window.node_close.map_or_else(
        || format!("[{start},HEAD)"),
        |end| format!("[{start},{end})"),
    )
}

/// Every open embedding row in the scope triple that NO open node window
/// covers — the verification read, deliberately a different shape from the
/// sweep's own query.
///
/// A different SHAPE, not the sweep's query renamed: an anti-join over OPEN
/// node windows rather than a correlation to the bounding one, so it can
/// observe a row that query never returned. It DOES reuse the `version_start`
/// comparison, deliberately — that comparison is what makes the check
/// generation-aware, and dropping it would pass any row whose identity is live
/// at HEAD however stale the embedding's own generation.
///
/// What it cannot see: rows outside this scope triple; the difference between
/// an embedding covered by its OWN generation and one covered by a later window
/// that happens to start at or before it; and — the blind spot it SHARES with
/// the sweep — a row multiplied by OVERLAPPING node windows, whose overlapping
/// OPEN window satisfies this `NOT EXISTS`. That shape never reaches here:
/// [`open_embedding_windows_with_bounding_node`] refuses it before any
/// classification runs.
///
/// # Errors
/// [`LibsqlError::Backend`] on a libsql read failure; [`LibsqlError::CorruptRow`]
/// if a stored `node_id` is unparseable.
async fn open_embeddings_without_live_node(
    tx: &Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
) -> Result<Vec<(NodeId, EmbeddingFacet, i64)>, LibsqlError> {
    let mut rows = tx
        .query(
            "SELECT e.node_id, e.version_start, e.facet
             FROM node_embeddings AS e
             WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3
               AND e.version_end IS NULL
               AND NOT EXISTS (
                 SELECT 1 FROM nodes AS n
                 WHERE n.scope_kind = e.scope_kind
                   AND n.artifact_id = e.artifact_id
                   AND n.branch = e.branch
                   AND n.node_id = e.node_id
                   AND n.version_end IS NULL
                   AND n.version_start <= e.version_start
               )",
            (scope_kind, artifact_id, branch),
        )
        .await?;
    let mut uncovered = Vec::new();
    while let Some(row) = rows.next().await? {
        uncovered.push((
            parse_node_id(&row.get::<String>(0)?)?,
            parse_facet(&row.get::<String>(2)?)?,
            row.get::<i64>(1)?,
        ));
    }
    Ok(uncovered)
}

/// Retires every embedding window left open behind a node absent at HEAD,
/// inside the caller's committed write transaction.
///
/// Retirement is an invariant of the transaction, not a property of the
/// eviction route: `top_k` filters the EMBEDDING window, so any route that
/// closes a node window without retiring its embedding resurfaces the vector at
/// HEAD. Runs AFTER the per-identity eviction close, which it therefore finds
/// nothing to do on that route.
///
/// Takes NO endpoint: each orphan retires at the close of the node window that
/// BOUNDS it, read in the same query that identifies it. A retirement endpoint
/// is a per-GENERATION fact, so neither a scalar a caller could supply nor a
/// value reduced over the identity's history can express it.
///
/// Ends with a VERIFICATION READ of a DIFFERENT shape
/// ([`open_embeddings_without_live_node`]), so a row this sweep's own query
/// never returned still becomes a loud rollback. Rows deliberately deferred to
/// a GDD overlay's lifecycle are the one exemption, and they are named rather
/// than re-derived.
///
/// # Errors
/// [`LibsqlError::CasDrift`], rolling the caller's whole transaction back, on an
/// embedding no node window bounds, an embedding inside MORE THAN ONE node
/// window, a corrupt negative bounding close, a row that changed underfoot, or
/// any uncovered row surviving the sweep.
/// [`LibsqlError::Backend`] on a libsql failure.
pub(crate) async fn sweep_orphan_embedding_windows(
    tx: &Transaction,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
) -> Result<usize, LibsqlError> {
    let candidates =
        open_embedding_windows_with_bounding_node(tx, scope_kind, artifact_id, branch).await?;
    if candidates.is_empty() {
        return Ok(0);
    }

    let mut retired = 0usize;
    let mut deferred: Vec<(NodeId, EmbeddingFacet, i64)> = Vec::new();
    for candidate in &candidates {
        if !candidate.bounded {
            return Err(LibsqlError::CasDrift {
                id: candidate.node_id.clone(),
                cause: CasDriftCause::CorruptHistory,
                detail: format!(
                    "open embedding row at {}, with no node window containing that snapshot",
                    candidate.version_start
                ),
            });
        }
        // An open bounding window makes this the LIVE generation: retiring it
        // would be a worse defect than the leak the sweep exists to close.
        let Some(close_value) = candidate.node_close else {
            continue;
        };
        if close_value < 0 {
            return Err(LibsqlError::CasDrift {
                id: candidate.node_id.clone(),
                cause: CasDriftCause::CorruptHistory,
                detail: format!("bounding node window carries the corrupt close {close_value}"),
            });
        }
        // Separate from the refusal above: a GDD overlay's promote/reconcile
        // lifecycle owns its durable vector state, so its close is legitimate
        // and simply not this sweep's to stamp.
        if crate::apply::is_gdd_working_band(Snapshot::new(close_value)) {
            deferred.push((
                candidate.node_id.clone(),
                candidate.facet,
                candidate.version_start,
            ));
            continue;
        }

        let changed = tx
            .execute(
                "UPDATE node_embeddings SET version_end = ?7
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND facet = ?5 AND version_start = ?6
                   AND version_end IS NULL",
                (
                    scope_kind,
                    artifact_id,
                    branch,
                    candidate.node_id.as_str(),
                    candidate.facet.as_str(),
                    candidate.version_start,
                    close_value,
                ),
            )
            .await?;
        if changed != 1 {
            return Err(LibsqlError::CasDrift {
                id: candidate.node_id.clone(),
                cause: CasDriftCause::CorruptHistory,
                detail: "orphan embedding row changed during sweep".to_string(),
            });
        }
        retired += 1;
    }

    let survivors = open_embeddings_without_live_node(tx, scope_kind, artifact_id, branch).await?;
    if let Some(survivor) = survivors.iter().find(|row| !deferred.contains(row)) {
        return Err(LibsqlError::CasDrift {
            id: survivor.0.clone(),
            cause: CasDriftCause::CorruptHistory,
            detail: format!(
                "{} open embedding rows still lack a live node after the sweep",
                survivors.len()
            ),
        });
    }
    Ok(retired)
}

impl LibsqlStorage {
    /// Exact nearest neighbours: every open row in scope is scored, so the
    /// answer never depends on how much of the ANN graph a search visited.
    async fn exact_top_k(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
    ) -> Result<Vec<SearchHit>, StorageError> {
        let _read_guard = self.lock_read().await;
        let (literal, where_clause, scope_params) = self
            .vector_query_parts(embedding, scope)
            .await
            .map_err(StorageError::from)?;

        // A plain scan, never `vector_top_k`: the DiskANN search visits at most
        // `search_l` candidates (default 200), so its output is approximate and
        // capped however large a `k` it is asked for, and that loss is silent.
        // The documented exact form is `ORDER BY vector_distance_cos(..) LIMIT k`
        // (libsql `benchmark/README.md`, the exact half of its recall test).
        //
        // A node holding a content AND a summary vector is ranked once, at its
        // nearer facet, so the `LIMIT` counts nodes rather than rows. `facet`
        // then identity break distance ties so equal distances order the same
        // on every run.
        let sql = format!(
            "SELECT scored.node_id, scored.distance, scored.facet,
                    scored.scope_kind, scored.artifact_id, scored.branch,
                    {NODE_PROJECTION}
             FROM (
                 SELECT node_id, facet, scope_kind, artifact_id, branch, distance,
                        ROW_NUMBER() OVER (
                            PARTITION BY scope_kind, artifact_id, branch, node_id
                            ORDER BY distance ASC NULLS LAST, facet ASC
                        ) AS facet_rank
                 FROM (
                     SELECT n.node_id, n.facet, n.scope_kind, n.artifact_id, n.branch,
                            vector_distance_cos(n.embedding, vector(?1)) AS distance
                     FROM node_embeddings n
                     WHERE {where_clause}
                 )
             ) AS scored
             LEFT JOIN nodes m
               ON m.scope_kind = scored.scope_kind AND m.artifact_id = scored.artifact_id
              AND m.branch = scored.branch AND m.node_id = scored.node_id
              AND m.version_end IS NULL
             WHERE scored.facet_rank = 1
             ORDER BY scored.distance ASC NULLS LAST, scored.facet ASC,
                      scored.scope_kind ASC, scored.artifact_id ASC, scored.branch ASC,
                      scored.node_id ASC
             LIMIT ?2"
        );
        let mut params: Vec<Value> = vec![Value::Text(literal), Value::Integer(i64::from(k.get()))];
        params.extend(scope_params);

        let mut rows = self
            .conn
            .query(&sql, params)
            .await
            .map_err(LibsqlError::from)?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.map_err(LibsqlError::from)? {
            out.push(embedding_row_to_hit(&row, false).map_err(StorageError::from)?);
        }
        Ok(out)
    }

    /// Validates the query width and renders the HEAD + scope filter shared by
    /// the exact and approximate searches.
    async fn vector_query_parts(
        &self,
        embedding: &[f32],
        scope: Option<&Scope>,
    ) -> Result<(String, String, Vec<Value>), LibsqlError> {
        let dim = self.require_vector_ready().await?;
        if embedding.len() != dim {
            return Err(LibsqlError::EmbeddingDimensionMismatch {
                expected: dim,
                actual: embedding.len(),
            });
        }

        // HEAD-only (WG6): a superseded vector never surfaces at HEAD.
        // Scope binds explicitly at `?3..=?5` because `?1` (query) and `?2`
        // (`k`) may appear after this clause in the SQL, where an anonymous `?`
        // would be numbered onto them.
        let mut clauses = vec!["n.version_end IS NULL".to_string()];
        let mut scope_params: Vec<Value> = Vec::new();
        if let Some(scope) = scope {
            let (scope_kind, artifact_id, branch) = scope_columns(scope);
            clauses.push("n.scope_kind = ?3".to_string());
            scope_params.push(Value::Text(scope_kind.to_string()));
            clauses.push("n.artifact_id = ?4".to_string());
            scope_params.push(Value::Text(artifact_id.to_string()));
            clauses.push("n.branch = ?5".to_string());
            scope_params.push(Value::Text(branch.to_string()));
        }
        Ok((
            vector_literal(embedding),
            clauses.join(" AND "),
            scope_params,
        ))
    }

    /// APPROXIMATE nearest neighbours through the `libsql_vector_idx` DiskANN
    /// index. Never the default: a search visits at most the index's `search_l`
    /// candidates, so recall is below 1 and results cap near `search_l`. Only a
    /// declared [`VectorSearchMode::Approximate`] selects it, and every hit
    /// reports itself approximate.
    async fn approximate_top_k(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
        candidates: NonZeroU32,
    ) -> Result<Vec<SearchHit>, StorageError> {
        let _read_guard = self.lock_read().await;
        let (literal, where_clause, scope_params) = self
            .vector_query_parts(embedding, scope)
            .await
            .map_err(StorageError::from)?;
        if !self.ann_index_present().await.map_err(StorageError::from)? {
            return Err(LibsqlError::VectorIndexAbsent.into());
        }

        // `vector_top_k` takes no filter, so HEAD and scope filter its output
        // after the declared candidate budget is spent.
        let mut params: Vec<Value> = vec![
            Value::Text(literal),
            Value::Integer(i64::from(candidates.get())),
        ];
        params.extend(scope_params);

        // `vector_top_k` exposes only `rowid` and its order does not survive
        // the `JOIN`, so distance is recomputed with the index's own metric
        // (cosine) and ordered explicitly.
        //
        // No SQL `LIMIT`: one node may hold several open facets, and a limit
        // counted in ROWS would let a node's second facet take the slot of
        // another node. Rows arrive nearest-first, so the first row per
        // identity IS its nearest facet; the walk stops at `k` identities.
        // `facet` breaks distance ties so the reported facet is deterministic.
        let sql = format!(
            "SELECT n.node_id,
                    vector_distance_cos(n.embedding, vector(?1)) AS distance,
                    n.facet, n.scope_kind, n.artifact_id, n.branch,
                    {NODE_PROJECTION}
             FROM vector_top_k('{ANN_INDEX}', vector(?1), ?2) AS v
             JOIN node_embeddings n ON n.rowid = v.rowid
             LEFT JOIN nodes m
               ON m.scope_kind = n.scope_kind AND m.artifact_id = n.artifact_id
              AND m.branch = n.branch AND m.node_id = n.node_id
              AND m.version_end IS NULL
             WHERE {where_clause}
             ORDER BY distance ASC NULLS LAST, n.facet ASC"
        );

        let mut rows = self
            .conn
            .query(&sql, params)
            .await
            .map_err(LibsqlError::from)?;
        let wanted = usize::try_from(k.get()).unwrap_or(usize::MAX);
        let mut seen: BTreeSet<(String, String, String, String)> = BTreeSet::new();
        let mut out = Vec::new();
        while out.len() < wanted
            && let Some(row) = rows.next().await.map_err(LibsqlError::from)?
        {
            let identity: (String, String, String, String) = (
                row.get(3).map_err(LibsqlError::from)?,
                row.get(4).map_err(LibsqlError::from)?,
                row.get(5).map_err(LibsqlError::from)?,
                row.get(0).map_err(LibsqlError::from)?,
            );
            if !seen.insert(identity) {
                continue;
            }
            out.push(embedding_row_to_hit(&row, true).map_err(StorageError::from)?);
        }
        Ok(out)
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

    /// Returns the `k` nearest [`SearchHit`]s to `embedding` under `mode`,
    /// optionally restricted to `scope`, each node once at its nearer facet.
    /// [`VectorSearchMode::Exact`] scans every open row;
    /// [`VectorSearchMode::Approximate`] asks the ANN index.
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
    async fn top_k_in(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
        mode: VectorSearchMode,
    ) -> Result<Vec<SearchHit>, StorageError> {
        match mode {
            VectorSearchMode::Exact => self.exact_top_k(embedding, k, scope).await,
            VectorSearchMode::Approximate { candidates } => {
                self.approximate_top_k(embedding, k, scope, candidates)
                    .await
            }
        }
    }

    /// Exact, all-or-none terminal embedding batch through the public port.
    ///
    /// # Errors
    /// See [`LibsqlStorage::apply_embedding_outcomes`].
    async fn apply_embedding_outcomes(
        &self,
        scope: &Scope,
        writes: Vec<EmbeddingWrite>,
    ) -> Result<EmbeddingApplyReport, StorageError> {
        LibsqlStorage::apply_embedding_outcomes(self, scope, writes)
            .await
            .map_err(StorageError::from)
    }
}

impl LibsqlStorage {
    /// Validates and persists one scope's complete vector/reject fanout.
    ///
    /// Validation is two-phase inside one `IMMEDIATE` transaction: every exact
    /// node anchor and vector HEAD is read first; only after all siblings pass
    /// does any vector window or node flag change. Direct flag updates touch
    /// only `embedding_rejected`, so stale caller copies cannot clobber content,
    /// locator, enrichment, or veracity.
    ///
    /// # Errors
    /// [`LibsqlError::CasDrift`] for duplicate ids, ineligible/non-committed
    /// targets, exact-anchor drift, corrupt duplicate HEADs, or a newer vector
    /// HEAD; [`LibsqlError::EmbeddingNonFinite`] for a non-finite component;
    /// typed vector configuration/dimension/driver errors otherwise.
    async fn apply_embedding_outcomes(
        &self,
        scope: &Scope,
        writes: Vec<EmbeddingWrite>,
    ) -> Result<EmbeddingApplyReport, LibsqlError> {
        if writes.is_empty() {
            return Ok(EmbeddingApplyReport::default());
        }

        // Validation reads the schema, so it runs under the gate too.
        let _write_guard = self.lock_write().await;
        self.prevalidate_embedding_outcomes(&writes).await?;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;
        let artifact = match scope {
            Scope::Artifact(artifact) => Some(artifact),
            Scope::Corpus => None,
        };
        if let Some(artifact) = artifact {
            reject_applied_checkpoint(&tx, artifact, "apply_embedding_outcomes").await?;
        }
        let report = self
            .write_prevalidated_embedding_outcomes(&tx, scope, &writes)
            .await?;
        if let Some(artifact) = artifact {
            bump_mutation_epoch(&tx, artifact).await?;
        }
        tx.commit().await?;
        Ok(report)
    }

    /// Runs the complete zero-write batch/configuration validation shared by
    /// ordinary vector application and the combined ingest-candidate
    /// transaction.
    pub(crate) async fn prevalidate_embedding_outcomes(
        &self,
        writes: &[EmbeddingWrite],
    ) -> Result<(), LibsqlError> {
        if writes.is_empty() {
            return Ok(());
        }

        let dim = self.require_vector_ready().await?;
        let mut ids = BTreeSet::new();
        for write in writes {
            if !ids.insert((write.node_id.clone(), write.facet)) {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: format!(
                        "embedding outcome batch carries a duplicate node identity for facet {}",
                        write.facet.as_str()
                    ),
                });
            }
            // `embedding_rejected` records a CONTENT reject; an over-cap summary
            // is split into nodes instead, so a flag for it would be a lie.
            if write.facet == EmbeddingFacet::Summary
                && matches!(write.outcome, EmbeddingOutcome::RejectedOverCap)
            {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "an over-cap summary is split, never recorded as a reject".to_string(),
                });
            }
            if let EmbeddingOutcome::Embedded(embedding) = &write.outcome {
                if embedding.len() != dim {
                    return Err(LibsqlError::EmbeddingDimensionMismatch {
                        expected: dim,
                        actual: embedding.len(),
                    });
                }
                if let Some((index, value)) = embedding
                    .iter()
                    .enumerate()
                    .find(|(_, value)| !value.is_finite())
                {
                    return Err(LibsqlError::EmbeddingNonFinite {
                        node_id: write.node_id.clone(),
                        index,
                        bits: value.to_bits(),
                    });
                }
            }
        }
        Ok(())
    }

    /// Runs exact-anchor/vector-head preflight and all vector/reject writes
    /// inside a caller-owned transaction.
    ///
    /// `writes` must already have passed
    /// [`Self::prevalidate_embedding_outcomes`]. Ordinary vector application
    /// and the ingest checkpoint both call this same body, so their mutation
    /// semantics cannot drift.
    pub(crate) async fn write_prevalidated_embedding_outcomes(
        &self,
        tx: &Transaction,
        scope: &Scope,
        writes: &[EmbeddingWrite],
    ) -> Result<EmbeddingApplyReport, LibsqlError> {
        if writes.is_empty() {
            return Ok(EmbeddingApplyReport::default());
        }
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut vector_heads = Vec::with_capacity(writes.len());

        // PRE-FLIGHT every sibling before the first mutation.
        for write in writes {
            let mut rows = tx
                .query(
                    // Every raw-text column the fingerprint covers casts to BLOB
                    // so it sees the bytes that were written: a tier-2 node's
                    // `name` is its whole source expression and its `content` is
                    // raw source, either of which may legally contain U+0000,
                    // where the text path stops (`crate::text`).
                    "SELECT version_start, locator_json,
                            CAST(kind AS BLOB) AS kind,
                            CAST(name AS BLOB) AS name,
                            CAST(content AS BLOB) AS content,
                            enrichment_status,
                            length(trim(json_extract(enrichment_json, '$.summary')))
                     FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND version_end IS NULL",
                    (scope_kind, artifact_id, branch, write.node_id.as_str()),
                )
                .await?;
            let Some(row) = rows.next().await? else {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::TargetAbsent,
                    detail: "embedding target has no open node row".to_string(),
                });
            };
            let version_start: i64 = row.get(0)?;
            let locator = row
                .get::<Option<String>>(1)?
                .as_deref()
                .map(serde_json::from_str::<Locator>)
                .transpose()?;
            // `kind`/`name` are NOT NULL in the schema, so a NULL here is
            // corruption rather than an absent value.
            let kind = crate::text::blob_text(&row, 2, "kind")?
                .ok_or_else(|| LibsqlError::CorruptRow("node kind is NULL".to_string()))?;
            let name = crate::text::blob_text(&row, 3, "name")?
                .ok_or_else(|| LibsqlError::CorruptRow("node name is NULL".to_string()))?;
            let content = crate::text::blob_text(&row, 4, "content")?;
            let enrichment_status: Option<String> = row.get(5)?;
            let summary_len: Option<i64> = row.get(6)?;
            if rows.next().await?.is_some() {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: "embedding target has multiple open node rows".to_string(),
                });
            }

            let open_snapshot = Snapshot::new(version_start);
            if !is_embedding_committed_snapshot(open_snapshot) {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: "embedding target is negative or a live working-band row".to_string(),
                });
            }
            if open_snapshot != write.expected_version_start {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: "embedding target version_start drifted".to_string(),
                });
            }
            let open_fingerprint = hylla_model::content_fingerprint(
                &kind,
                &name,
                content.as_deref(),
                locator.as_ref(),
            );
            if open_fingerprint != write.expected_content_fingerprint {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: "embedding target content fingerprint drifted".to_string(),
                });
            }
            let core = NodeCore {
                id: write.node_id.clone(),
                scope: scope.clone(),
                kind: kind.into(),
                name: name.into(),
                locator,
                content,
                ..Default::default()
            };
            match write.facet {
                EmbeddingFacet::Content => {
                    if !matches!(core.embedding_eligibility(), EmbeddingEligibility::Eligible) {
                        return Err(LibsqlError::CasDrift {
                            id: write.node_id.clone(),
                            cause: CasDriftCause::MalformedIntent,
                            detail: "embedding target is structurally ineligible".to_string(),
                        });
                    }
                }
                // A summary vector with no summary behind it would be filed
                // under text that does not exist; containers qualify, content
                // eligibility does not apply.
                EmbeddingFacet::Summary => {
                    let enriched = enrichment_status.as_deref()
                        == Some(crate::apply::enrichment_status_str(
                            hylla_model::EnrichmentStatus::Enriched,
                        ));
                    if !enriched || summary_len.unwrap_or(0) == 0 {
                        return Err(LibsqlError::CasDrift {
                            id: write.node_id.clone(),
                            cause: CasDriftCause::MalformedIntent,
                            detail: "summary embedding target has no accepted summary".to_string(),
                        });
                    }
                }
            }

            let mut vector_rows = tx
                .query(
                    "SELECT version_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND version_end IS NULL",
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        write.node_id.as_str(),
                        write.facet.as_str(),
                    ),
                )
                .await?;
            let vector_head = match vector_rows.next().await? {
                Some(row) => Some(row.get::<i64>(0)?),
                None => None,
            };
            if vector_rows.next().await?.is_some() {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: "embedding target has multiple open vector rows".to_string(),
                });
            }
            if vector_head
                .map(Snapshot::new)
                .is_some_and(|head| !is_embedding_committed_snapshot(head))
            {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: "embedding target has a negative or working-band vector head"
                        .to_string(),
                });
            }
            if vector_head.is_some_and(|head| head > write.expected_version_start.value()) {
                return Err(LibsqlError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: "embedding target has a newer open vector row".to_string(),
                });
            }
            vector_heads.push(vector_head);
        }

        let mut report = EmbeddingApplyReport::default();
        for (write, vector_head) in writes.iter().zip(vector_heads) {
            match &write.outcome {
                EmbeddingOutcome::Embedded(embedding) => {
                    let literal = vector_literal(embedding);
                    match vector_head {
                        Some(prior) if prior < write.expected_version_start.value() => {
                            tx.execute(
                                "UPDATE node_embeddings SET version_end = ?6
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND version_end IS NULL",
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    write.expected_version_start.value(),
                                ),
                            )
                            .await?;
                            tx.execute(
                                "INSERT INTO node_embeddings
                                    (scope_kind, artifact_id, branch, node_id, facet, embedding,
                                     version_start, version_end)
                                 VALUES (?1, ?2, ?3, ?4, ?5, vector(?6), ?7, NULL)",
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    literal.as_str(),
                                    write.expected_version_start.value(),
                                ),
                            )
                            .await?;
                        }
                        Some(_) => {
                            tx.execute(
                                "UPDATE node_embeddings SET embedding = vector(?6)
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND version_end IS NULL",
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    literal.as_str(),
                                ),
                            )
                            .await?;
                        }
                        None => {
                            tx.execute(
                                "INSERT INTO node_embeddings
                                    (scope_kind, artifact_id, branch, node_id, facet, embedding,
                                     version_start, version_end)
                                 VALUES (?1, ?2, ?3, ?4, ?5, vector(?6), ?7, NULL)",
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    literal.as_str(),
                                    write.expected_version_start.value(),
                                ),
                            )
                            .await?;
                        }
                    }
                    // The reject flag is the content facet's; a summary vector
                    // landing must not clear a content reject.
                    if write.facet == EmbeddingFacet::Content {
                        let changed = tx
                            .execute(
                                "UPDATE nodes SET embedding_rejected = 0
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND version_start = ?5
                                   AND version_end IS NULL",
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.expected_version_start.value(),
                                ),
                            )
                            .await?;
                        if changed != 1 {
                            return Err(LibsqlError::CasDrift {
                                id: write.node_id.clone(),
                                cause: CasDriftCause::CorruptHistory,
                                detail: "embedding target changed during batch write".to_string(),
                            });
                        }
                    }
                    report.embedded += 1;
                }
                EmbeddingOutcome::RejectedOverCap => {
                    match vector_head {
                        Some(prior) if prior < write.expected_version_start.value() => {
                            tx.execute(
                                "UPDATE node_embeddings SET version_end = ?6
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND version_end IS NULL",
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    write.expected_version_start.value(),
                                ),
                            )
                            .await?;
                        }
                        Some(_) => {
                            tx.execute(
                                "DELETE FROM node_embeddings
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND version_start = ?6
                                   AND version_end IS NULL",
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    write.expected_version_start.value(),
                                ),
                            )
                            .await?;
                        }
                        None => {}
                    }
                    let changed = tx
                        .execute(
                            "UPDATE nodes SET embedding_rejected = 1
                             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                               AND node_id = ?4 AND version_start = ?5 AND version_end IS NULL",
                            (
                                scope_kind,
                                artifact_id,
                                branch,
                                write.node_id.as_str(),
                                write.expected_version_start.value(),
                            ),
                        )
                        .await?;
                    if changed != 1 {
                        return Err(LibsqlError::CasDrift {
                            id: write.node_id.clone(),
                            cause: CasDriftCause::CorruptHistory,
                            detail: "embedding target changed during batch write".to_string(),
                        });
                    }
                    report.rejected_over_cap += 1;
                }
            }
        }

        Ok(report)
    }

    /// Test-only low-level vector-window writer.
    ///
    /// Production consumers use [`VectorIndex::apply_embedding_outcomes`];
    /// this helper intentionally bypasses node version/content/eligibility and
    /// flag coordination solely so focused storage tests can seed malformed or
    /// stale vector-window states and assert the adapter's lower-level typed
    /// errors.
    ///
    /// WINDOW SEMANTICS (mirrors the `nodes`-table time-travel idiom):
    /// - First embedding for the identity ⇒ INSERT one open row at `snapshot`.
    /// - Re-embed at a LATER `snapshot` than the open row ⇒ CLOSE the prior row
    ///   (`version_end = snapshot`) and OPEN a fresh one — both rows stay
    ///   physically present, so a superseded vector is time-travellable, never
    ///   lost, and `top_k` (HEAD-only) returns just the new one.
    /// - Re-embed at the SAME `snapshot` as the open row ⇒ overwrite its
    ///   embedding IN PLACE (window unchanged). Embeddings are a DERIVED
    ///   side-index (like activation), so the latest vector wins at HEAD without
    ///   minting a spurious backward window; the equal-snapshot case is an
    ///   idempotent re-embed, not a history event.
    /// - Re-embed at a STRICTLY-EARLIER `snapshot` than the open row ⇒ a
    ///   forward-only REJECT ([`LibsqlError::EmbeddingSnapshotNotForward`], DL-92):
    ///   the open row is NEWER, so an in-place overwrite would let a stale /
    ///   out-of-order writer CLOBBER the newer HEAD vector. Zero writes (the txn is
    ///   rolled back) — never a silent backward clobber.
    ///
    /// Runs the read + close + insert in ONE `Immediate` transaction so a
    /// concurrent reader never observes the closed-but-not-yet-reopened gap.
    ///
    /// # Errors
    /// Returns [`LibsqlError::VectorNotConfigured`] if no width is set,
    /// [`LibsqlError::VectorSchemaMissing`] if the width is configured but the
    /// index DDL never ran (configure-after-ensure),
    /// [`LibsqlError::EmbeddingDimensionMismatch`] if `embedding.len() !=` the
    /// configured width, [`LibsqlError::EmbeddingSnapshotNotForward`] if
    /// `snapshot` is strictly earlier than the identity's open embedding row
    /// (stale-writer clobber, DL-92), or [`LibsqlError::Backend`] on a libsql
    /// failure.
    #[cfg(test)]
    pub(crate) async fn upsert_node_embedding(
        &self,
        scope: &Scope,
        node_id: &NodeId,
        snapshot: Snapshot,
        embedding: &[f32],
    ) -> Result<(), LibsqlError> {
        self.upsert_node_embedding_facet(
            scope,
            node_id,
            EmbeddingFacet::Content,
            snapshot,
            embedding,
        )
        .await
    }

    /// [`Self::upsert_node_embedding`] for an explicit facet.
    #[cfg(test)]
    pub(crate) async fn upsert_node_embedding_facet(
        &self,
        scope: &Scope,
        node_id: &NodeId,
        facet: EmbeddingFacet,
        snapshot: Snapshot,
        embedding: &[f32],
    ) -> Result<(), LibsqlError> {
        let facet = facet.as_str();
        let dim = self.require_vector_ready().await?;
        if embedding.len() != dim {
            return Err(LibsqlError::EmbeddingDimensionMismatch {
                expected: dim,
                actual: embedding.len(),
            });
        }
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let literal = vector_literal(embedding);

        let _write_guard = self.lock_write().await;
        let tx = self
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await?;
        let artifact = match scope {
            Scope::Artifact(artifact) => Some(artifact),
            Scope::Corpus => None,
        };
        if let Some(artifact) = artifact {
            reject_applied_checkpoint(&tx, artifact, "upsert_node_embedding").await?;
        }

        // AF8 coherence guard: the `(scope, node_id)` identity MUST exist in
        // `nodes` (ANY window) before an embedding is filed under it. An embedding
        // is a DERIVED side-index OF a node; a caller typo swapping ids/scopes
        // would otherwise file B's vector under A's scope, and a scoped `top_k(A)`
        // would surface a PHANTOM hit `get_node(A, B)` can never resolve. Checked
        // INSIDE this write txn so a concurrent node eviction cannot race the guard.
        // On reject the txn is dropped (rolled back) — ZERO writes.
        let node_exists = {
            let mut rows = tx
                .query(
                    "SELECT 1 FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                     LIMIT 1",
                    (scope_kind, artifact_id, branch, node_id.as_str()),
                )
                .await?;
            rows.next().await?.is_some()
        };
        if !node_exists {
            tx.rollback().await?;
            return Err(LibsqlError::EmbeddingForUnknownNode {
                scope: scope.clone(),
                id: node_id.clone(),
            });
        }

        // The identity's currently-open (HEAD) row's `version_start`, if any.
        let open_start: Option<i64> = {
            let mut rows = tx
                .query(
                    "SELECT version_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND version_end IS NULL",
                    (scope_kind, artifact_id, branch, node_id.as_str(), facet),
                )
                .await?;
            match rows.next().await? {
                Some(row) => Some(row.get(0)?),
                None => None,
            }
        };

        match open_start {
            // Forward re-embed: close the prior open window AT `snapshot`, then
            // open a fresh row — the prior embedding survives as history.
            Some(prior) if prior < snapshot.value() => {
                tx.execute(
                    "UPDATE node_embeddings SET version_end = ?6
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND version_end IS NULL",
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        node_id.as_str(),
                        facet,
                        snapshot.value(),
                    ),
                )
                .await?;
                tx.execute(
                    "INSERT INTO node_embeddings
                        (scope_kind, artifact_id, branch, node_id, facet, embedding,
                         version_start, version_end)
                     VALUES (?1, ?2, ?3, ?4, ?5, vector(?6), ?7, NULL)",
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        node_id.as_str(),
                        facet,
                        literal.as_str(),
                        snapshot.value(),
                    ),
                )
                .await?;
            }
            // Idempotent re-embed at the SAME snapshot as the open row: overwrite
            // its vector in place, keeping its window. The latest vector wins at
            // HEAD without minting a spurious backward window.
            Some(prior) if prior == snapshot.value() => {
                tx.execute(
                    "UPDATE node_embeddings SET embedding = vector(?6)
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND version_end IS NULL",
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        node_id.as_str(),
                        facet,
                        literal.as_str(),
                    ),
                )
                .await?;
            }
            // Stale / out-of-order writer (DL-92): the open row is at a STRICTLY
            // LATER snapshot than this write, so overwriting it in place would
            // clobber the newer HEAD vector. Forward-only reject — roll the txn
            // back (zero writes) and surface both bands typed, never a silent
            // backward clobber. (`prior < snapshot` and `prior == snapshot` are
            // handled above, so this arm is exactly `prior > snapshot`.)
            Some(prior) => {
                tx.rollback().await?;
                return Err(LibsqlError::EmbeddingSnapshotNotForward {
                    id: node_id.clone(),
                    open: prior,
                    attempted: snapshot.value(),
                });
            }
            // First embedding for this identity: open a fresh row at `snapshot`.
            None => {
                tx.execute(
                    "INSERT INTO node_embeddings
                        (scope_kind, artifact_id, branch, node_id, facet, embedding,
                         version_start, version_end)
                     VALUES (?1, ?2, ?3, ?4, ?5, vector(?6), ?7, NULL)",
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        node_id.as_str(),
                        facet,
                        literal.as_str(),
                        snapshot.value(),
                    ),
                )
                .await?;
            }
        }

        if let Some(artifact) = artifact {
            bump_mutation_epoch(&tx, artifact).await?;
        }
        tx.commit().await?;
        Ok(())
    }
}

/// Whether a node/vector head is committed for embedding-outcome purposes.
///
/// Legacy raw band-zero values `0..SCALE` remain committed content under
/// Snapshot's DL-71 compatibility ruling even though their non-zero remainder
/// makes `Snapshot::is_committed` unsuitable here. Negative raw values are
/// corruption, and positive GDD working-band values are uncommitted.
fn is_embedding_committed_snapshot(snapshot: Snapshot) -> bool {
    snapshot.value() >= 0 && !crate::apply::is_gdd_working_band(snapshot)
}

/// Renders `embedding` as the `[f1,f2,...]` JSON-array text `vector(...)`
/// parses.
fn vector_literal(embedding: &[f32]) -> String {
    let parts: Vec<String> = embedding.iter().map(f32::to_string).collect();
    format!("[{}]", parts.join(","))
}

/// Open-node columns a vector row joins to, at result columns 6..=8. LEFT, not
/// inner: an inner join would silently drop a vector whose node row is missing,
/// under-returning `k`; the NULL it yields instead is refused by
/// [`embedding_row_to_hit`].
const NODE_PROJECTION: &str = "m.kind, m.name, m.veracity";

/// Reconstructs one [`SearchHit`] from a `top_k` result row of
/// `(node_id, distance, facet, scope_kind, artifact_id, branch, kind, name,
/// veracity)`.
///
/// `kind`/`name`/`veracity` come from the node's OPEN row so filters, pooling
/// and the rank blend see the same projection keyword hits carry. An open
/// vector with no open node row is a broken store and fails as
/// [`LibsqlError::CorruptRow`] naming the node, never an empty-kind hit.
/// `language` stays `None`: `nodes` stores none.
///
/// `score` = `1 - cos_distance` (cosine SIMILARITY), a strictly monotone
/// DECREASING transform of the row's `vector_distance_cos` (col 1): nearest
/// (distance 0 ⇒ score 1) ranks highest, so `score` order and distance order
/// AGREE — an exact match scores best. Never hardcoded `0.0` (the pre-fix
/// value that masked the missing-`ORDER BY` bug).
///
/// `vector_distance_cos` is NULL when a vector is zero-MAGNITUDE (cosine is
/// undefined without a direction — a degenerate query or a stored all-zero
/// embedding). Such rows carry NO similarity signal, so they sort LAST
/// (`NULLS LAST` in the query) and score `0.0` (worst) — a value COMPUTED from
/// the undefined distance, distinct from the pre-fix unconditional hardcode.
fn embedding_row_to_hit(row: &Row, approximate: bool) -> Result<SearchHit, LibsqlError> {
    let node_id: String = row.get(0)?;
    let id = parse_node_id(&node_id)?;
    let distance: Option<f64> = row.get(1)?;
    let facet = parse_facet(&row.get::<String>(2)?)?;
    let (Some(kind), Some(name)) = (row.get::<Option<String>>(6)?, row.get::<Option<String>>(7)?)
    else {
        return Err(LibsqlError::CorruptRow(format!(
            "open embedding for node {node_id:?} has no open node row"
        )));
    };
    let veracity: Option<f64> = row.get(8)?;
    Ok(SearchHit {
        id,
        kind: kind.into(),
        name: name.into(),
        language: None,
        // Cosine similarity: monotone-decreasing in distance so score-order
        // and distance-order agree. `f32` to match `SearchHit::score`. NULL
        // (undefined cosine, zero-magnitude vector) ⇒ worst score, ranked last.
        score: distance.map_or(0.0, |d| (1.0 - d) as f32),
        veracity: crate::search::hit_veracity(veracity, &node_id)?,
        matched_facet: Some(facet),
        approximate: Some(approximate),
        match_tier: hylla_model::MatchTier::Blended,
        explored: None,
    })
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeIdBuilder};
    use pretty_assertions::assert_eq;

    use super::*;

    /// The snapshot the generic vector tests stamp their embeddings at — a
    /// committed band (open at HEAD). WG6 stamps embeddings at snapshot bands;
    /// these HEAD-recall tests use ONE band, so the exact value is immaterial as
    /// long as the row stays `version_end IS NULL`.
    fn s1() -> Snapshot {
        Snapshot::committed(1).expect("committed(1)")
    }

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

    /// Seeds a minimal OPEN `nodes` row for `(scope, id)` so the AF8 existence
    /// guard in [`LibsqlStorage::upsert_node_embedding`] is satisfied — an
    /// embedding may only be filed under a node the graph actually contains. Raw
    /// INSERT (a real libsql row) of the smallest shape the guard reads (identity,
    /// the NOT NULL `kind`/`name`, an open window). Uses insert-or-ignore so
    /// re-seeding the same identity (re-embed tests) is a no-op.
    async fn seed_node(storage: &LibsqlStorage, scope: &Scope, id: &NodeId) {
        let (sk, aid, br) = scope_columns(scope);
        storage
            .conn
            .execute(
                "INSERT OR IGNORE INTO nodes
                    (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end)
                 VALUES (?1, ?2, ?3, ?4, 'fn', 'thing', ?5, NULL)",
                (
                    sk,
                    aid,
                    br,
                    id.as_str(),
                    Snapshot::committed(1).expect("committed(1)").value(),
                ),
            )
            .await
            .expect("seed node row");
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

        seed_node(&storage, &scope, &id).await;
        let mut embedding = [0.0_f32; TEST_DIM];
        embedding[0] = 1.0;
        storage
            .upsert_node_embedding(&scope, &id, s1(), &embedding)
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

    /// Locks the candidate-pool COUNT against the EMPTY expression index.
    /// `ANALYZE` + `PRAGMA optimize` populate `sqlite_stat1`, which is exactly
    /// what can push the planner onto `node_embeddings_vec_idx` (empty b-tree)
    /// as a covering index for a bare `COUNT(*)` → `total == 0` → silent
    /// `Ok(vec![])` from every vector search. Real embedded libsql, real
    /// `configure_embedding_dim`, populated table: hits MUST still come back.
    #[tokio::test]
    async fn top_k_survives_analyze_populating_planner_stats() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-analyze", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        let mut query = [0.0_f32; TEST_DIM];
        query[0] = 1.0;
        let id = NodeIdBuilder::new(&artifact).segment("analyzed").build();
        seed_node(&storage, &scope, &id).await;
        storage
            .upsert_node_embedding(&scope, &id, s1(), &query)
            .await
            .expect("upsert analyzed");

        storage
            .conn
            .execute_batch("ANALYZE; PRAGMA optimize;")
            .await
            .expect("ANALYZE + PRAGMA optimize");

        let k = NonZeroU32::new(1).unwrap();
        let hits = storage.top_k(&query, k, Some(&scope)).await.expect("top_k");
        assert_eq!(
            hits.len(),
            1,
            "post-ANALYZE top_k returned nothing: the candidate-pool COUNT hit the empty vector expression index"
        );
        assert_eq!(hits[0].id, id);
    }

    /// Acceptance (a)+(c): an EXACT-match query returns its own id FIRST with
    /// the best (highest, ~1.0) score, and score is a REAL similarity, never
    /// the pre-fix hardcoded `0.0`. Plants the query vector itself plus two
    /// progressively-farther vectors; the identical row must lead.
    #[tokio::test]
    async fn top_k_exact_match_ranks_first_with_best_real_score() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-exact", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        // Query == the exact vector filed under `hit`.
        let mut query = [0.0_f32; TEST_DIM];
        query[0] = 1.0;

        let exact_id = NodeIdBuilder::new(&artifact).segment("exact").build();
        seed_node(&storage, &scope, &exact_id).await;
        storage
            .upsert_node_embedding(&scope, &exact_id, s1(), &query)
            .await
            .expect("upsert exact");

        // A farther decoy (orthogonal, cos distance 1) so `top_k` has a real
        // choice to get wrong.
        let mut far = [0.0_f32; TEST_DIM];
        far[1] = 1.0;
        let far_id = NodeIdBuilder::new(&artifact).segment("far").build();
        seed_node(&storage, &scope, &far_id).await;
        storage
            .upsert_node_embedding(&scope, &far_id, s1(), &far)
            .await
            .expect("upsert far");

        let k = NonZeroU32::new(2).unwrap();
        let hits = storage.top_k(&query, k, Some(&scope)).await.expect("top_k");
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].id, exact_id, "the exact match must rank FIRST");
        assert!(
            hits[0].score > 0.99,
            "exact-match score must be ~1.0 (cosine similarity), got {}",
            hits[0].score
        );
        assert_ne!(
            hits[0].score, 0.0,
            "score must be real, never hardcoded 0.0"
        );
        assert!(
            hits[0].score > hits[1].score,
            "nearer hit must score strictly higher: {} vs {}",
            hits[0].score,
            hits[1].score
        );
    }

    /// Acceptance (b)+(c): with `k >= 3` planted at KNOWN, strictly-increasing
    /// cosine distances, results come back in strict distance order (nearest
    /// first) and scores are strictly monotone-DECREASING — locking the
    /// missing-`ORDER BY` bug (unordered JOIN output) closed.
    #[tokio::test]
    async fn top_k_returns_strictly_distance_ordered_results() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-order", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        // Query = e0. Planted vectors at strictly-increasing cosine distance:
        //   near  = e0            (cos sim 1.0    → distance 0.0)
        //   mid   = e0 + e1       (cos sim ~0.707 → distance ~0.293)
        //   far   = e1            (cos sim 0.0    → distance 1.0)
        let mut query = [0.0_f32; TEST_DIM];
        query[0] = 1.0;

        let mut near = [0.0_f32; TEST_DIM];
        near[0] = 1.0;
        let mut mid = [0.0_f32; TEST_DIM];
        mid[0] = 1.0;
        mid[1] = 1.0;
        let mut far = [0.0_f32; TEST_DIM];
        far[1] = 1.0;

        let near_id = NodeIdBuilder::new(&artifact).segment("near").build();
        let mid_id = NodeIdBuilder::new(&artifact).segment("mid").build();
        let far_id = NodeIdBuilder::new(&artifact).segment("far").build();
        for (id, e) in [(&near_id, near), (&mid_id, mid), (&far_id, far)] {
            seed_node(&storage, &scope, id).await;
            storage
                .upsert_node_embedding(&scope, id, s1(), &e)
                .await
                .expect("upsert ordered");
        }

        let k = NonZeroU32::new(3).unwrap();
        let hits = storage.top_k(&query, k, Some(&scope)).await.expect("top_k");
        assert_eq!(hits.len(), 3);
        let order: Vec<_> = hits.iter().map(|h| h.id.clone()).collect();
        assert_eq!(
            order,
            vec![near_id, mid_id, far_id],
            "hits must be strictly ordered nearest-first by cosine distance"
        );
        assert!(
            hits[0].score > hits[1].score && hits[1].score > hits[2].score,
            "scores must be strictly monotone-decreasing with distance: {:?}",
            hits.iter().map(|h| h.score).collect::<Vec<_>>()
        );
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

        seed_node(&storage, &scope, &id).await;
        seed_node(&storage, &other_scope, &other_id).await;
        let embedding = [1.0_f32; TEST_DIM];
        storage
            .upsert_node_embedding(&scope, &id, s1(), &embedding)
            .await
            .unwrap();
        storage
            .upsert_node_embedding(&other_scope, &other_id, s1(), &embedding)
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
            seed_node(&storage, &target_scope, &id).await;
            storage
                .upsert_node_embedding(&target_scope, &id, s1(), &e)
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
            seed_node(&storage, &decoy_scope, &id).await;
            storage
                .upsert_node_embedding(&decoy_scope, &id, s1(), &e)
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

    /// The default search is exact: more open rows than the ANN index's default
    /// `search_l` (200), and `k` beyond it, must return the true top-`k`.
    /// Row `rank` sits at angle `rank * STEP` from the query, so cosine distance
    /// rises strictly with `rank` and the brute-force answer is known by
    /// construction; rows go in permuted so rowid order is not the answer.
    #[tokio::test]
    async fn exact_vector_search_returns_true_top_k_beyond_search_l() {
        let storage = store().await;
        let (query, brute_force) = seed_ranked_arc(&storage).await;

        let hits = storage
            .top_k(&query, NonZeroU32::new(ARC_K as u32).expect("k > 0"), None)
            .await
            .expect("top_k");
        let got: Vec<NodeId> = hits.into_iter().map(|h| h.id).collect();
        assert_eq!(got.len(), ARC_K, "exact search must return all k hits");
        assert_eq!(got, brute_force, "exact search must equal brute force");
    }

    /// Why the index path is not the default: on the same fixture it returns
    /// fewer than `k`, with no error — and every hit says it is approximate.
    #[tokio::test]
    async fn approximate_top_k_under_returns_past_search_l() {
        let storage = approximate_store(200).await;
        let (query, _) = seed_ranked_arc(&storage).await;

        let hits = storage
            .top_k_in(
                &query,
                NonZeroU32::new(ARC_K as u32).expect("k > 0"),
                None,
                approximate(ARC_ROWS),
            )
            .await
            .expect("approximate top_k");
        assert!(
            hits.len() < ARC_K,
            "index search is expected to stop near search_l; got {}",
            hits.len()
        );
        assert!(!hits.is_empty(), "precondition: the index answered");
        assert!(
            hits.iter().all(|h| h.approximate == Some(true)),
            "an approximate hit claimed to be exact: {hits:?}"
        );
    }

    /// No mode argument selects the exact scan, and its hits say exact.
    #[tokio::test]
    async fn top_k_without_a_mode_runs_the_exact_path() {
        let storage = store().await;
        let (query, brute_force) = seed_ranked_arc(&storage).await;
        let k = NonZeroU32::new(ARC_K as u32).expect("k > 0");

        let default = storage.top_k(&query, k, None).await.expect("top_k");
        let exact = storage
            .top_k_in(&query, k, None, VectorSearchMode::Exact)
            .await
            .expect("exact top_k");
        assert_eq!(default, exact, "no mode must be the exact mode");
        let got: Vec<NodeId> = default.iter().map(|h| h.id.clone()).collect();
        assert_eq!(got, brute_force);
        assert!(
            default.iter().all(|h| h.approximate == Some(false)),
            "an exact hit did not state it is exact"
        );
    }

    /// Every `sqlite_master` object the ANN index owns: the index row itself
    /// and the DiskANN shadow table plus its helper index.
    async fn ann_objects(storage: &LibsqlStorage) -> Vec<String> {
        let mut rows = storage
            .conn
            .query(
                "SELECT name FROM sqlite_master
                 WHERE name LIKE 'node_embeddings_vec_idx%' ORDER BY name",
                (),
            )
            .await
            .expect("read sqlite_master");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("next row") {
            out.push(row.get::<String>(0).expect("name"));
        }
        out
    }

    /// An exact-mode store pays for no ANN index: no index row, no shadow.
    #[tokio::test]
    async fn exact_declaration_builds_no_ann_index() {
        let storage = store().await;
        let (query, brute_force) = seed_ranked_arc(&storage).await;
        assert_eq!(ann_objects(&storage).await, Vec::<String>::new());
        let hits = storage
            .top_k(&query, NonZeroU32::new(ARC_K as u32).expect("k > 0"), None)
            .await
            .expect("exact top_k needs no index");
        let got: Vec<NodeId> = hits.into_iter().map(|h| h.id).collect();
        assert_eq!(got, brute_force);
    }

    fn ann_params(search_l: u32) -> AnnIndexParams {
        let n = |v: u32| NonZeroU32::new(v).expect("> 0");
        AnnIndexParams::new(
            n(search_l),
            n(70),
            n(24),
            1.2,
            hylla_model::NeighborCompression::Float32,
        )
        .expect("valid index parameters")
    }

    /// A schema-ready store at [`TEST_DIM`] declaring the ANN index.
    async fn approximate_store(search_l: u32) -> LibsqlStorage {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("dim > 0"))
            .expect("configure_embedding_dim");
        storage
            .configure_vector_index(VectorIndexDeclaration::Approximate(ann_params(search_l)))
            .expect("declare index");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    async fn stored_index(storage: &LibsqlStorage) -> Option<String> {
        stored_ann_index_sql(&storage.conn)
            .await
            .expect("read index ddl")
    }

    /// The declared parameters are the ones the index is built with, read
    /// back from `sqlite_master` rather than from the renderer.
    #[tokio::test]
    async fn approximate_index_ddl_carries_the_declared_parameters() {
        let storage = approximate_store(37).await;
        let ddl = stored_index(&storage).await.expect("index built");
        assert_eq!(ddl, ann_index_sql(&ann_params(37)));
        for param in [
            "'metric=cosine'",
            "'search_l=37'",
            "'insert_l=70'",
            "'max_neighbors=24'",
            "'alpha=1.2'",
            "'compress_neighbors=float32'",
        ] {
            assert!(ddl.contains(param), "{param} missing from {ddl}");
        }
        assert_eq!(
            ann_objects(&storage).await,
            vec![
                "node_embeddings_vec_idx".to_string(),
                "node_embeddings_vec_idx_shadow".to_string(),
                "node_embeddings_vec_idx_shadow_idx".to_string(),
            ]
        );
    }

    /// The declared `search_l` reaches the search: on one fixture and one
    /// candidate budget, a small list stops well short of `k` and a list
    /// wider than the corpus returns the brute-force answer.
    #[tokio::test]
    async fn declared_search_l_changes_approximate_results() {
        let k = NonZeroU32::new(ARC_K as u32).expect("k > 0");
        let narrow = approximate_store(8).await;
        let (query, brute_force) = seed_ranked_arc(&narrow).await;
        let narrow_hits = narrow
            .top_k_in(&query, k, None, approximate(ARC_ROWS))
            .await
            .expect("narrow search");

        let wide = approximate_store(2 * ARC_ROWS as u32).await;
        seed_ranked_arc(&wide).await;
        let wide_hits = wide
            .top_k_in(&query, k, None, approximate(ARC_ROWS))
            .await
            .expect("wide search");

        // The walk's output stops near, not exactly at, `search_l`.
        assert!(
            narrow_hits.len() < ARC_K / 4,
            "search_l=8 must stop far short of k={ARC_K}; got {}",
            narrow_hits.len()
        );
        let wide_ids: Vec<NodeId> = wide_hits.into_iter().map(|h| h.id).collect();
        assert_eq!(
            wide_ids, brute_force,
            "a list wider than the corpus is exact"
        );
    }

    /// An approximate query against a corpus with no index is refused by
    /// type, never answered by an exact scan or an opaque driver error.
    #[tokio::test]
    async fn approximate_search_without_an_index_fails_loud() {
        let storage = store().await;
        let (query, _) = seed_ranked_arc(&storage).await;
        let err = storage
            .top_k_in(
                &query,
                NonZeroU32::new(5).expect("k > 0"),
                None,
                approximate(ARC_ROWS),
            )
            .await
            .expect_err("no index, no approximate answer");
        let StorageError::Backend(cause) = err else {
            panic!("expected a backend-wrapped cause, got {err:?}");
        };
        assert!(
            matches!(
                cause.downcast_ref::<LibsqlError>(),
                Some(LibsqlError::VectorIndexAbsent)
            ),
            "got {cause:?}"
        );
    }

    #[tokio::test]
    async fn a_second_different_index_declaration_is_refused() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .configure_vector_index(VectorIndexDeclaration::Exact)
            .expect("first");
        storage
            .configure_vector_index(VectorIndexDeclaration::Exact)
            .expect("same again is idempotent");
        let err = storage
            .configure_vector_index(VectorIndexDeclaration::Approximate(ann_params(10)))
            .expect_err("different");
        assert!(matches!(err, LibsqlError::VectorIndexReconfigured { .. }));
    }

    /// One on-disk corpus reopened under each declaration in turn: exact drops
    /// the index, approximate builds it over the stored vectors, changed
    /// parameters rebuild it, and an undeclared handle leaves it untouched.
    #[tokio::test]
    async fn reopening_under_another_declaration_converges_the_index() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("corpus.db");
        let open = |declared: Option<VectorIndexDeclaration>| {
            let path = path.clone();
            async move {
                let storage = LibsqlStorage::open_local(&path).await.expect("open");
                storage
                    .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("> 0"))
                    .expect("dim");
                if let Some(declared) = declared {
                    storage.configure_vector_index(declared).expect("declare");
                }
                storage.ensure_schema().await.expect("ensure_schema");
                storage
            }
        };
        let k = NonZeroU32::new(10).expect("k > 0");

        let exact = open(Some(VectorIndexDeclaration::Exact)).await;
        let (query, brute_force) = seed_ranked_arc(&exact).await;
        assert_eq!(stored_index(&exact).await, None);
        drop(exact);

        let wide = VectorIndexDeclaration::Approximate(ann_params(2 * ARC_ROWS as u32));
        let built = open(Some(wide)).await;
        assert_eq!(
            stored_index(&built).await,
            Some(ann_index_sql(&ann_params(2 * ARC_ROWS as u32)))
        );
        let hits = built
            .top_k_in(&query, k, None, approximate(ARC_ROWS))
            .await
            .expect("index built over the vectors already stored");
        let ids: Vec<NodeId> = hits.into_iter().map(|h| h.id).collect();
        assert_eq!(ids, brute_force[..10].to_vec());
        drop(built);

        let rebuilt = open(Some(VectorIndexDeclaration::Approximate(ann_params(50)))).await;
        assert_eq!(
            stored_index(&rebuilt).await,
            Some(ann_index_sql(&ann_params(50)))
        );
        drop(rebuilt);

        let undeclared = open(None).await;
        assert_eq!(
            stored_index(&undeclared).await,
            Some(ann_index_sql(&ann_params(50)))
        );
        drop(undeclared);

        let back_to_exact = open(Some(VectorIndexDeclaration::Exact)).await;
        assert_eq!(ann_objects(&back_to_exact).await, Vec::<String>::new());
    }

    fn approximate(candidates: usize) -> VectorSearchMode {
        VectorSearchMode::Approximate {
            candidates: NonZeroU32::new(u32::try_from(candidates).expect("fits"))
                .expect("candidates > 0"),
        }
    }

    const ARC_ROWS: usize = 700;
    const ARC_K: usize = 675;

    /// Seeds `ARC_ROWS` open vectors whose cosine distance from the returned
    /// query rises strictly with rank; returns the query and the brute-force
    /// top-`ARC_K` ids.
    async fn seed_ranked_arc(storage: &LibsqlStorage) -> ([f32; TEST_DIM], Vec<NodeId>) {
        const ROWS: usize = ARC_ROWS;
        const K: usize = ARC_K;
        const STEP: f64 = std::f64::consts::PI / 1000.0;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/vector-exact", "main").expect("artifact ref");
        let scope = Scope::Artifact(artifact.clone());
        let id_at = |rank: usize| {
            NodeIdBuilder::new(&artifact)
                .segment(format!("n{rank:04}"))
                .build()
        };
        let vector_at = |rank: usize| {
            let theta = rank as f64 * STEP;
            let mut e = [0.0_f32; TEST_DIM];
            e[0] = theta.cos() as f32;
            e[1] = theta.sin() as f32;
            e
        };

        for i in 0..ROWS {
            let rank = (i * 337) % ROWS;
            let id = id_at(rank);
            seed_node(storage, &scope, &id).await;
            storage
                .upsert_node_embedding(&scope, &id, s1(), &vector_at(rank))
                .await
                .expect("upsert embedding");
        }

        let mut query = [0.0_f32; TEST_DIM];
        query[0] = 1.0;
        let brute_force: Vec<NodeId> = {
            let cos_distance = |e: &[f32; TEST_DIM]| {
                let dot: f64 = e.iter().zip(&query).map(|(a, b)| f64::from(a * b)).sum();
                let norm = |v: &[f32]| v.iter().map(|x| f64::from(x * x)).sum::<f64>().sqrt();
                1.0 - dot / (norm(e) * norm(&query))
            };
            let mut ranked: Vec<(f64, usize)> = (0..ROWS)
                .map(|r| (cos_distance(&vector_at(r)), r))
                .collect();
            ranked.sort_by(|a, b| a.0.total_cmp(&b.0));
            assert!(
                ranked.iter().enumerate().all(|(i, (_, r))| i == *r),
                "fixture must rank rows by construction"
            );
            ranked.iter().take(K).map(|(_, r)| id_at(*r)).collect()
        };
        (query, brute_force)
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

        seed_node(&storage, &scope, &id).await;
        let mut embedding = vec![0.0_f32; dim];
        embedding[0] = 1.0;
        storage
            .upsert_node_embedding(&scope, &id, s1(), &embedding)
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
            .upsert_node_embedding(&scope, &id, s1(), &[0.0_f32; TEST_DIM])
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
            .upsert_node_embedding(&scope, &id, s1(), &[0.0_f32; TEST_DIM + 3])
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

    /// Reads the raw `(version_start, version_end)` rows for one identity,
    /// ordered by `version_start` — the WG6 window surface the time-travel test
    /// asserts on (the port `top_k`/`get_node` only expose HEAD).
    async fn embedding_windows(
        storage: &LibsqlStorage,
        scope: &Scope,
        id: &NodeId,
    ) -> Vec<(i64, Option<i64>)> {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut rows = storage
            .conn
            .query(
                "SELECT version_start, version_end FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                 ORDER BY version_start",
                (scope_kind, artifact_id, branch, id.as_str()),
            )
            .await
            .expect("window query");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push((row.get(0).expect("start"), row.get(1).expect("end")));
        }
        out
    }

    /// Acceptance (a): re-embedding at a LATER snapshot CLOSES the prior open
    /// window and OPENS a new one — NO clobber. Both rows stay physically
    /// present (a superseded vector is time-travellable), and the close boundary
    /// equals the new snapshot (half-open windows abut).
    #[tokio::test]
    async fn re_embed_at_later_snapshot_closes_prior_window_and_opens_new() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-timetravel", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();

        let v1 = Snapshot::committed(1).expect("committed(1)");
        let v2 = Snapshot::committed(2).expect("committed(2)");
        let mut e1 = [0.0_f32; TEST_DIM];
        e1[0] = 1.0;
        let mut e2 = [0.0_f32; TEST_DIM];
        e2[1] = 1.0;

        seed_node(&storage, &scope, &id).await;
        storage
            .upsert_node_embedding(&scope, &id, v1, &e1)
            .await
            .expect("first embedding at v1");
        assert_eq!(
            embedding_windows(&storage, &scope, &id).await,
            vec![(v1.value(), None)],
            "first embedding = one open row at v1"
        );

        storage
            .upsert_node_embedding(&scope, &id, v2, &e2)
            .await
            .expect("re-embed at v2");
        assert_eq!(
            embedding_windows(&storage, &scope, &id).await,
            vec![(v1.value(), Some(v2.value())), (v2.value(), None)],
            "re-embed at v2 closes [v1,v2) and opens [v2,HEAD) — no clobber"
        );
    }

    /// Acceptance (b): `top_k` returns HEAD rows ONLY. Upsert `e1` at v1, then
    /// supersede with `e2` at v2; a query for `e1` must recall the identity via
    /// its CURRENT (HEAD) vector — the closed [v1,v2) row never surfaces, even
    /// though its vector is a closer match to the `e1` query.
    #[tokio::test]
    async fn top_k_returns_head_row_only_after_supersede() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-head-only", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();

        let v1 = Snapshot::committed(1).expect("committed(1)");
        let v2 = Snapshot::committed(2).expect("committed(2)");
        let mut e1 = [0.0_f32; TEST_DIM];
        e1[0] = 1.0;
        let mut e2 = [0.0_f32; TEST_DIM];
        e2[1] = 1.0;

        seed_node(&storage, &scope, &id).await;
        storage
            .upsert_node_embedding(&scope, &id, v1, &e1)
            .await
            .expect("embed e1 at v1");
        storage
            .upsert_node_embedding(&scope, &id, v2, &e2)
            .await
            .expect("supersede with e2 at v2");

        // Exactly ONE hit (the HEAD row), never two — the closed row is filtered.
        let k = NonZeroU32::new(10).unwrap();
        let hits = storage
            .top_k(&e1, k, Some(&scope))
            .await
            .expect("top_k after supersede");
        assert_eq!(
            hits.len(),
            1,
            "only the open (HEAD) row is recalled, never the closed [v1,v2) row"
        );
        assert_eq!(hits[0].id, id);
    }

    /// Acceptance (a) edge: a re-embed at the SAME snapshot overwrites the open
    /// row's vector IN PLACE (no new window, no clobber-into-history) — an
    /// idempotent re-embed, not a history event.
    #[tokio::test]
    async fn re_embed_at_same_snapshot_overwrites_in_place() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-inplace", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();
        let v1 = Snapshot::committed(1).expect("committed(1)");

        let mut e1 = [0.0_f32; TEST_DIM];
        e1[0] = 1.0;
        let mut e2 = [0.0_f32; TEST_DIM];
        e2[2] = 1.0;
        seed_node(&storage, &scope, &id).await;
        storage
            .upsert_node_embedding(&scope, &id, v1, &e1)
            .await
            .expect("embed at v1");
        storage
            .upsert_node_embedding(&scope, &id, v1, &e2)
            .await
            .expect("re-embed at the same v1");
        assert_eq!(
            embedding_windows(&storage, &scope, &id).await,
            vec![(v1.value(), None)],
            "same-snapshot re-embed keeps ONE open row (in-place overwrite)"
        );
    }

    /// RIDER acceptance (i) / DL-92: a re-embed at a STRICTLY-EARLIER snapshot
    /// than the identity's currently-open (HEAD) row is a TYPED forward-only
    /// REJECT — never an in-place clobber of the newer HEAD vector. The stale
    /// write leaves the open [v2,HEAD) row byte-untouched (zero writes; the txn
    /// rolled back), and the error names BOTH bands (`open` v2 vs `attempted` v1).
    #[tokio::test]
    async fn re_embed_at_strictly_earlier_snapshot_is_a_typed_forward_only_reject() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-stale-writer", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("thing").build();

        let v1 = Snapshot::committed(1).expect("committed(1)");
        let v2 = Snapshot::committed(2).expect("committed(2)");
        let mut head = [0.0_f32; TEST_DIM];
        head[0] = 1.0;
        let mut stale = [0.0_f32; TEST_DIM];
        stale[1] = 1.0;

        seed_node(&storage, &scope, &id).await;
        // The HEAD row is opened at the LATER snapshot v2.
        storage
            .upsert_node_embedding(&scope, &id, v2, &head)
            .await
            .expect("open the HEAD embedding at v2");

        // A stale writer attempts to embed at the EARLIER snapshot v1 → reject.
        let err = storage
            .upsert_node_embedding(&scope, &id, v1, &stale)
            .await
            .expect_err("a strictly-earlier snapshot must not clobber the newer HEAD row");
        assert!(
            matches!(
                err,
                LibsqlError::EmbeddingSnapshotNotForward { id: ref eid, open, attempted }
                    if eid == &id && open == v2.value() && attempted == v1.value()
            ),
            "earlier-snapshot embed must fail loud naming both bands, got {err:?}"
        );

        // Zero writes: the open row is still exactly [v2,HEAD) — never rewound to
        // v1, never split into a spurious second window, its vector unchanged.
        assert_eq!(
            embedding_windows(&storage, &scope, &id).await,
            vec![(v2.value(), None)],
            "the stale earlier-snapshot write must leave the HEAD row untouched"
        );
        let k = NonZeroU32::new(1).unwrap();
        let hits = storage
            .top_k(&head, k, Some(&scope))
            .await
            .expect("top_k recalls the untouched HEAD vector");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, id);
    }

    /// Acceptance (c): a PRE-WG6 `node_embeddings` table (identity-only PK, no
    /// version columns) migrates ADDITIVELY on `ensure_vector_schema` — every
    /// row backfilled to committed band 1 open at HEAD (zero loss), recallable
    /// through `top_k`. Idempotent: a second `ensure_vector_schema` is a no-op.
    #[tokio::test]
    async fn pre_wg6_table_migrates_additively_and_is_idempotent() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        // Pre-WG6 shape: identity-only PK, NO version columns.
        storage
            .conn
            .execute_batch(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, embedding F32_BLOB(8) NOT NULL,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id));
                 CREATE INDEX node_embeddings_vec_idx
                     ON node_embeddings (libsql_vector_idx(embedding));",
            )
            .await
            .expect("seed pre-wg6 table");
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-migrate", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("legacy").build();
        let (sk, aid, br) = scope_columns(&scope);
        storage
            .conn
            .execute(
                "INSERT INTO node_embeddings (scope_kind, artifact_id, branch, node_id, embedding)
                 VALUES (?1, ?2, ?3, ?4, vector('[1,0,0,0,0,0,0,0]'))",
                (sk, aid, br, id.as_str()),
            )
            .await
            .expect("seed a legacy embedding row");

        // Migrate via ensure_schema at the matching width.
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure width 8");
        storage
            .ensure_schema()
            .await
            .expect("ensure_schema migrates");
        // A vector hit projects its node row, so the legacy vector needs one.
        seed_node(&storage, &scope, &id).await;

        // The legacy row survived, backfilled to committed(1) open at HEAD.
        assert_eq!(
            embedding_windows(&storage, &scope, &id).await,
            vec![(Snapshot::committed(1).expect("committed(1)").value(), None)],
            "legacy embedding backfilled to committed(1), open at HEAD (zero loss)"
        );
        // Recallable through top_k at HEAD.
        let mut query = [0.0_f32; TEST_DIM];
        query[0] = 1.0;
        let k = NonZeroU32::new(1).unwrap();
        let hits = storage
            .top_k(&query, k, Some(&scope))
            .await
            .expect("top_k after migration");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, id);

        // Idempotent: a second ensure_schema is a no-op (no re-migrate error).
        storage
            .ensure_schema()
            .await
            .expect("second ensure_schema is idempotent over the migrated table");
        assert_eq!(
            embedding_windows(&storage, &scope, &id).await,
            vec![(Snapshot::committed(1).expect("committed(1)").value(), None)],
            "second ensure leaves the migrated row unchanged"
        );
    }

    /// Acceptance (c) fail-loud: a DRIFTED pre-WG6 table (no PK, so duplicate
    /// identities exist) cannot backfill onto a single snapshot without losing a
    /// vector — the migration REJECTS loudly with
    /// [`LibsqlError::VectorMigrationBackfillConflict`], never a silent
    /// last-writer-wins drop.
    #[tokio::test]
    async fn migration_fails_loud_on_impossible_backfill_duplicate_identities() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        // Drifted/foreign shape: NO PK, so duplicate identities are possible.
        storage
            .conn
            .execute_batch(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, embedding F32_BLOB(8) NOT NULL);
                 CREATE INDEX node_embeddings_vec_idx
                     ON node_embeddings (libsql_vector_idx(embedding));",
            )
            .await
            .expect("seed a drifted no-PK table");
        // Two rows for the SAME identity — the impossible-backfill collision.
        for lit in ["[1,0,0,0,0,0,0,0]", "[0,1,0,0,0,0,0,0]"] {
            storage
                .conn
                .execute(
                    &format!(
                        "INSERT INTO node_embeddings VALUES ('artifact','a','main','n1', vector('{lit}'))"
                    ),
                    (),
                )
                .await
                .expect("seed duplicate identity row");
        }
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                err,
                LibsqlError::VectorMigrationBackfillConflict { duplicates } if duplicates == 1
            ),
            "duplicate-identity migration must fail loud, got {err:?}"
        );
    }

    /// V1 unit: `classify_wg6` reads the FULL WG6 shape, not just `version_start`
    /// presence. A table with `version_start` but no `version_end`, or with
    /// `version_start` OUTSIDE the PK, is `Partial` (named), never `Versioned`.
    #[test]
    fn classify_wg6_flags_partial_shapes_by_full_shape() {
        assert_eq!(classify_wg6(&[]), Wg6Shape::Absent);
        // Clean pre-WG6: identity-only PK, no version columns.
        assert_eq!(
            classify_wg6(&[("node_id".into(), 4), ("embedding".into(), 0),]),
            Wg6Shape::PreWg6
        );
        // Full WG6: version_start in PK + version_end present.
        assert_eq!(
            classify_wg6(&[
                ("node_id".into(), 4),
                ("version_start".into(), 5),
                ("version_end".into(), 0),
            ]),
            Wg6Shape::Versioned
        );
        // Partial: version_start present but version_end missing.
        assert_eq!(
            classify_wg6(&[("version_start".into(), 5)]),
            Wg6Shape::Partial {
                missing: "version_end column".into()
            }
        );
        // Partial: both columns present but version_start NOT in the PK.
        assert_eq!(
            classify_wg6(&[("version_start".into(), 0), ("version_end".into(), 0),]),
            Wg6Shape::Partial {
                missing: "version_start in PRIMARY KEY".into()
            }
        );
    }

    /// V1 end-to-end: a PARTIAL WG6 `node_embeddings` (carries `version_start` but
    /// NO `version_end`) is REJECTED LOUD on `ensure_vector_schema` — the old
    /// `version_start`-only completeness probe accepted it, then `top_k` / the
    /// superseding upsert referenced the absent `version_end` and failed at
    /// RUNTIME. The full-shape probe fails typed BEFORE any such op, naming the
    /// missing piece.
    #[tokio::test]
    async fn partial_wg6_table_missing_version_end_fails_loud_on_ensure() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        // version_start IN the PK, but NO version_end column — a drifted/partial
        // migration.
        storage
            .conn
            .execute_batch(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, embedding F32_BLOB(8) NOT NULL,
                     version_start INTEGER NOT NULL,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start));",
            )
            .await
            .expect("seed a partial WG6 table (no version_end)");
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                &err,
                LibsqlError::VectorSchemaPartialWg6 { missing } if missing.contains("version_end")
            ),
            "partial WG6 (missing version_end) must fail loud naming it, got {err:?}"
        );
    }

    /// V1 end-to-end: `version_start` present as a plain column but OUTSIDE the
    /// PK is ALSO partial — a re-embed would clobber history (the PK can't hold a
    /// second row per identity). Rejected loud, never accepted as versioned.
    #[tokio::test]
    async fn version_start_outside_pk_fails_loud_on_ensure() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, embedding F32_BLOB(8) NOT NULL,
                     version_start INTEGER NOT NULL, version_end INTEGER,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id));",
            )
            .await
            .expect("seed version_start-outside-PK table");
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                &err,
                LibsqlError::VectorSchemaPartialWg6 { missing } if missing.contains("PRIMARY KEY")
            ),
            "version_start outside the PK must fail loud, got {err:?}"
        );
    }

    /// V2 migration-race close (manual ordering): a PRE-WG6 table on a shared file,
    /// two handles. Handle A migrates and then accepts a v2 embedding; handle B —
    /// which observed the SAME pre-WG6 shape (asserted below, documenting the race
    /// window) — must NOT rebuild the now-versioned table and regress A's row. The
    /// in-txn re-probe makes B a no-op, so A's v2 window SURVIVES (no reset to the
    /// backfill band, no PK-collision rollback).
    #[tokio::test]
    async fn interleaved_migration_race_preserves_winners_v2_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("migrate-race.db");
        let a = LibsqlStorage::open_local(&path).await.expect("open a");
        let b = LibsqlStorage::open_local(&path).await.expect("open b");
        // Full base schema (nodes table needed for the AF8 upsert guard).
        a.ensure_schema().await.expect("a base schema");
        // Replace the (vector-less) state with a PRE-WG6 node_embeddings table +
        // one legacy embedding row.
        a.conn
            .execute_batch(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, embedding F32_BLOB(8) NOT NULL,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id));
                 CREATE INDEX node_embeddings_vec_idx
                     ON node_embeddings (libsql_vector_idx(embedding));",
            )
            .await
            .expect("seed pre-WG6 table on shared file");
        a.configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure a @ 8");
        b.configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure b @ 8");

        let artifact = ArtifactRef::new("github.com/hylla-io/migrate-race", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("legacy").build();
        seed_node(&a, &scope, &id).await;
        let (sk, aid, br) = scope_columns(&scope);
        a.conn
            .execute(
                "INSERT INTO node_embeddings (scope_kind, artifact_id, branch, node_id, embedding)
                 VALUES (?1, ?2, ?3, ?4, vector('[1,0,0,0,0,0,0,0]'))",
                (sk, aid, br, id.as_str()),
            )
            .await
            .expect("seed legacy embedding");

        // B observes the pre-WG6 shape (the race window: it would decide "migrate").
        assert_eq!(
            b.embeddings_wg6_shape().await.expect("b shape"),
            Wg6Shape::PreWg6,
            "b sees a migratable pre-WG6 table before a migrates"
        );

        // A migrates (in-txn) and then supersedes the legacy row with a v2 vector.
        a.ensure_vector_schema().await.expect("a migrates");
        let v2 = Snapshot::committed(2).expect("committed(2)");
        let mut e2 = [0.0_f32; TEST_DIM];
        e2[1] = 1.0;
        a.upsert_node_embedding(&scope, &id, v2, &e2)
            .await
            .expect("a writes v2");

        // B, having observed pre-WG6, now runs its migration. The in-txn re-probe
        // must see the table is already versioned and NO-OP — never rebuild it.
        b.ensure_vector_schema()
            .await
            .expect("b's migration re-probes and no-ops");

        // A's v2 window SURVIVED: [committed(1), committed(2)) closed + [committed(2), HEAD) open.
        let v1 = Snapshot::committed(1).expect("committed(1)");
        assert_eq!(
            embedding_windows(&a, &scope, &id).await,
            vec![(v1.value(), Some(v2.value())), (v2.value(), None)],
            "b's racing migration must not regress or destroy a's committed v2 row"
        );
    }

    /// V3: `upsert_node_embedding` REJECTS an embedding for a `(scope, node_id)`
    /// with no row in `nodes` (AF8 coherence) — a caller typo would otherwise file
    /// a PHANTOM vector a scoped `top_k` surfaces but `get_node` can never resolve.
    /// A legit upsert (node seeded) is unaffected, and the reject writes NOTHING
    /// (top_k stays empty).
    #[tokio::test]
    async fn upsert_for_unknown_node_is_rejected_phantom_free() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-phantom", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let ghost = NodeIdBuilder::new(&artifact).segment("ghost").build();

        // No node seeded → the embedding has no host node → loud reject.
        let err = storage
            .upsert_node_embedding(&scope, &ghost, s1(), &[1.0_f32; TEST_DIM])
            .await
            .unwrap_err();
        assert!(
            matches!(
                &err,
                LibsqlError::EmbeddingForUnknownNode { id, .. } if id == &ghost
            ),
            "phantom upsert must fail loud EmbeddingForUnknownNode, got {err:?}"
        );

        // ZERO writes: a scoped top_k surfaces nothing (no orphaned embedding).
        let k = NonZeroU32::new(10).unwrap();
        let hits = storage
            .top_k(&[1.0_f32; TEST_DIM], k, Some(&scope))
            .await
            .expect("top_k after rejected phantom");
        assert!(
            hits.is_empty(),
            "a rejected phantom upsert must leave the index empty, got {hits:?}"
        );

        // Legit path unaffected: seed the node, upsert succeeds, recall works.
        let real = NodeIdBuilder::new(&artifact).segment("real").build();
        seed_node(&storage, &scope, &real).await;
        let mut e = [0.0_f32; TEST_DIM];
        e[0] = 1.0;
        storage
            .upsert_node_embedding(&scope, &real, s1(), &e)
            .await
            .expect("legit upsert unaffected by the guard");
        let hits = storage
            .top_k(&e, NonZeroU32::new(1).unwrap(), Some(&scope))
            .await
            .expect("top_k recalls the legit embedding");
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].id, real);
    }

    fn eligible_node(
        artifact: &ArtifactRef,
        segment: &str,
        snapshot: Snapshot,
    ) -> hylla_model::Node {
        let mut node = hylla_test_support::fixtures::make_node(artifact, segment, snapshot.value());
        node.core.content = Some(format!("eligible content for {segment}"));
        node
    }

    /// Content-bearing node with a real file locator, so structural
    /// `evict_file_paths` can retire it.
    fn located_eligible_node(
        artifact: &ArtifactRef,
        segment: &str,
        snapshot: Snapshot,
        file_path: &str,
    ) -> hylla_model::Node {
        let mut node = eligible_node(artifact, segment, snapshot);
        let hash = hylla_model::HashHex::parse("aaaaaaaaaaaaaaaa").expect("fixture hash");
        node.core.locator = Some(Locator {
            file_path: file_path.into(),
            start_byte: 0,
            end_byte: 10,
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 0,
            region_hash: hash.clone(),
            file_raw_hash: hash.clone(),
            file_norm_hash: hash,
        });
        node
    }

    /// Ordinary committed structural eviction carrying one unrelated marker
    /// that supplies the exact batch close snapshot.
    fn eviction_changeset(
        artifact: &ArtifactRef,
        file_path: &str,
        snapshot: Snapshot,
    ) -> hylla_model::ChangeSet {
        hylla_model::ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: vec![file_path.into()],
            nodes: vec![eligible_node(artifact, "eviction-marker", snapshot)],
            edges: Vec::new(),
        }
    }

    fn embedded_write(node: &hylla_model::Node, axis: usize) -> EmbeddingWrite {
        let mut embedding = vec![0.0_f32; TEST_DIM];
        embedding[axis] = 1.0;
        EmbeddingWrite {
            node_id: node.core.id.clone(),
            facet: EmbeddingFacet::Content,
            expected_version_start: node.version.version_start,
            expected_content_fingerprint: node.core.content_fingerprint(),
            outcome: EmbeddingOutcome::Embedded(embedding),
        }
    }

    fn rejected_write(node: &hylla_model::Node) -> EmbeddingWrite {
        EmbeddingWrite {
            node_id: node.core.id.clone(),
            facet: EmbeddingFacet::Content,
            expected_version_start: node.version.version_start,
            expected_content_fingerprint: node.core.content_fingerprint(),
            outcome: EmbeddingOutcome::RejectedOverCap,
        }
    }

    async fn apply_nodes(storage: &LibsqlStorage, scope: Scope, nodes: Vec<hylla_model::Node>) {
        storage
            .apply(hylla_test_support::fixtures::make_changeset(scope, nodes))
            .await
            .expect("seed exact nodes");
    }

    async fn rejected_flag(storage: &LibsqlStorage, scope: &Scope, id: &NodeId) -> bool {
        storage
            .get_node(scope, id)
            .await
            .expect("read target")
            .core
            .embedding_rejected
    }

    async fn scoped_hits(storage: &LibsqlStorage, scope: &Scope) -> Vec<SearchHit> {
        storage
            .top_k(
                &[1.0_f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
                NonZeroU32::new(32).expect("32"),
                Some(scope),
            )
            .await
            .expect("top_k")
    }

    fn corrupt_embedding_head_cases() -> [(&'static str, i64); 3] {
        [
            ("negative-off-boundary", -1),
            ("negative-boundary", -Snapshot::SCALE),
            (
                "positive-gdd-working",
                Snapshot::working(1, 1).expect("working(1,1)").value(),
            ),
        ]
    }

    async fn rewrite_open_node_start(
        storage: &LibsqlStorage,
        scope: &Scope,
        id: &NodeId,
        version_start: i64,
    ) {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let changed = storage
            .conn
            .execute(
                "UPDATE nodes SET version_start = ?5
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND version_end IS NULL",
                (scope_kind, artifact_id, branch, id.as_str(), version_start),
            )
            .await
            .expect("rewrite raw node head");
        assert_eq!(changed, 1, "rewrite exactly one raw node head");
    }

    async fn insert_raw_vector_head(
        storage: &LibsqlStorage,
        scope: &Scope,
        id: &NodeId,
        version_start: i64,
    ) {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        storage
            .conn
            .execute(
                "INSERT INTO node_embeddings
                    (scope_kind, artifact_id, branch, node_id, facet, embedding,
                     version_start, version_end)
                 VALUES (?1, ?2, ?3, ?4, 'content', vector('[1,0,0,0,0,0,0,0]'), ?5, NULL)",
                (scope_kind, artifact_id, branch, id.as_str(), version_start),
            )
            .await
            .expect("insert raw vector head");
    }

    /// Test-only corruption helper. Duplicate open node rows must remain in a
    /// committed band so this isolates duplicate-HEAD detection from the
    /// separate negative/working-band guards.
    async fn insert_raw_duplicate_open_node(
        storage: &LibsqlStorage,
        scope: &Scope,
        id: &NodeId,
        version_start: i64,
    ) {
        assert!(
            is_embedding_committed_snapshot(Snapshot::new(version_start)),
            "raw duplicate node start stays in the committed band"
        );
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let changed = storage
            .conn
            .execute(
                "INSERT INTO nodes
                    (scope_kind, artifact_id, branch, node_id, kind, name, file_path,
                     locator_json, version_start, version_end, enrichment_json,
                     enrichment_status, review_due, review_pass, content, veracity,
                     embedding_rejected)
                 SELECT scope_kind, artifact_id, branch, node_id, kind, name, file_path,
                        locator_json, ?5, NULL, enrichment_json,
                        enrichment_status, review_due, review_pass, content, veracity,
                        embedding_rejected
                 FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                   AND version_end IS NULL",
                (scope_kind, artifact_id, branch, id.as_str(), version_start),
            )
            .await
            .expect("insert raw duplicate open node");
        assert_eq!(changed, 1, "duplicate exactly one raw open node");
    }

    async fn open_node_starts(storage: &LibsqlStorage, scope: &Scope, id: &NodeId) -> Vec<i64> {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut rows = storage
            .conn
            .query(
                "SELECT version_start FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                   AND version_end IS NULL
                 ORDER BY version_start",
                (scope_kind, artifact_id, branch, id.as_str()),
            )
            .await
            .expect("raw open-node starts query");
        let mut starts = Vec::new();
        while let Some(row) = rows.next().await.expect("raw open-node starts row") {
            starts.push(row.get(0).expect("raw open-node version_start"));
        }
        starts
    }

    async fn raw_rejected_flag(storage: &LibsqlStorage, scope: &Scope, id: &NodeId) -> bool {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut rows = storage
            .conn
            .query(
                "SELECT embedding_rejected FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND version_end IS NULL",
                (scope_kind, artifact_id, branch, id.as_str()),
            )
            .await
            .expect("raw rejected-flag query");
        let row = rows
            .next()
            .await
            .expect("raw rejected-flag row read")
            .expect("open node row");
        row.get::<i64>(0).expect("embedding_rejected integer") != 0
    }

    /// Duplicate ids are rejected before the transaction and write nothing.
    #[tokio::test]
    async fn batch_rejects_duplicate_ids_before_writes() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-batch-dup", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let node = eligible_node(&artifact, "target", s1());
        apply_nodes(&storage, scope.clone(), vec![node.clone()]).await;

        let err = storage
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&node, 0), rejected_write(&node)],
            )
            .await
            .expect_err("duplicate id must reject");
        assert!(matches!(err, LibsqlError::CasDrift { .. }));
        assert!(!rejected_flag(&storage, &scope, &node.core.id).await);
        assert!(scoped_hits(&storage, &scope).await.is_empty());
    }

    /// Raw negative and positive-working node heads are corruption, never
    /// exact committed anchors. Each case follows a valid sibling in the same
    /// batch, proving preflight rejection leaves every sibling unchanged.
    #[tokio::test]
    async fn batch_rejects_corrupt_node_heads_with_valid_sibling_zero_write() {
        for (label, corrupt_start) in corrupt_embedding_head_cases() {
            let storage = store().await;
            let artifact =
                ArtifactRef::new(format!("github.com/hylla-io/node-head-{label}"), "main").unwrap();
            let scope = Scope::Artifact(artifact.clone());
            let sibling = eligible_node(&artifact, "valid-sibling", s1());
            let target = eligible_node(&artifact, "corrupt-target", s1());
            apply_nodes(
                &storage,
                scope.clone(),
                vec![sibling.clone(), target.clone()],
            )
            .await;
            rewrite_open_node_start(&storage, &scope, &target.core.id, corrupt_start).await;

            let mut corrupt = rejected_write(&target);
            corrupt.expected_version_start = Snapshot::new(corrupt_start);
            let err = storage
                .apply_embedding_outcomes(&scope, vec![embedded_write(&sibling, 0), corrupt])
                .await
                .expect_err("corrupt node head rejects whole batch");
            assert!(
                matches!(err, LibsqlError::CasDrift { .. }),
                "{label}: typed drift"
            );
            assert!(
                embedding_windows(&storage, &scope, &sibling.core.id)
                    .await
                    .is_empty(),
                "{label}: valid sibling vector stayed absent"
            );
            assert!(
                embedding_windows(&storage, &scope, &target.core.id)
                    .await
                    .is_empty(),
                "{label}: corrupt target vector stayed absent"
            );
            assert!(
                !raw_rejected_flag(&storage, &scope, &sibling.core.id).await,
                "{label}: valid sibling flag stayed clear"
            );
            assert!(
                !raw_rejected_flag(&storage, &scope, &target.core.id).await,
                "{label}: corrupt target flag stayed clear"
            );
        }
    }

    /// Raw negative and positive-working vector heads are corruption, never
    /// history to normalize. Each case follows a valid sibling in one batch;
    /// the corrupt row and both node flags remain byte-logically unchanged.
    #[tokio::test]
    async fn batch_rejects_corrupt_vector_heads_with_valid_sibling_zero_write() {
        for (label, corrupt_start) in corrupt_embedding_head_cases() {
            let storage = store().await;
            let artifact =
                ArtifactRef::new(format!("github.com/hylla-io/vector-head-{label}"), "main")
                    .unwrap();
            let scope = Scope::Artifact(artifact.clone());
            let sibling = eligible_node(&artifact, "valid-sibling", s1());
            let target = eligible_node(&artifact, "corrupt-target", s1());
            apply_nodes(
                &storage,
                scope.clone(),
                vec![sibling.clone(), target.clone()],
            )
            .await;
            insert_raw_vector_head(&storage, &scope, &target.core.id, corrupt_start).await;

            let err = storage
                .apply_embedding_outcomes(
                    &scope,
                    vec![embedded_write(&sibling, 0), rejected_write(&target)],
                )
                .await
                .expect_err("corrupt vector head rejects whole batch");
            assert!(
                matches!(err, LibsqlError::CasDrift { .. }),
                "{label}: typed drift"
            );
            assert!(
                embedding_windows(&storage, &scope, &sibling.core.id)
                    .await
                    .is_empty(),
                "{label}: valid sibling vector stayed absent"
            );
            assert_eq!(
                embedding_windows(&storage, &scope, &target.core.id).await,
                vec![(corrupt_start, None)],
                "{label}: corrupt vector head stayed unchanged"
            );
            assert!(
                !raw_rejected_flag(&storage, &scope, &sibling.core.id).await,
                "{label}: valid sibling flag stayed clear"
            );
            assert!(
                !raw_rejected_flag(&storage, &scope, &target.core.id).await,
                "{label}: corrupt target flag stayed clear"
            );
        }
    }

    /// A SQLite error after the first terminal node mutation rolls back the
    /// complete batch. The trigger's predicate proves the first sibling flag
    /// was already changed when the second sibling's update aborts.
    #[tokio::test]
    async fn batch_rolls_back_after_a_late_terminal_node_mutation_error() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/embed-batch-rollback", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let first = eligible_node(&artifact, "first", s1());
        let second = eligible_node(&artifact, "second", s1());
        apply_nodes(&storage, scope.clone(), vec![first.clone(), second.clone()]).await;
        storage
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&first, 0), embedded_write(&second, 1)],
            )
            .await
            .expect("seed sibling vectors");

        storage
            .conn
            .execute_batch(&format!(
                "CREATE TEMP TRIGGER rollback_after_first_embedding_reject
                 BEFORE UPDATE OF embedding_rejected ON nodes
                 WHEN NEW.node_id = '{}' AND (
                     SELECT embedding_rejected FROM nodes
                     WHERE node_id = '{}' AND version_end IS NULL
                 ) = 1
                 BEGIN
                     SELECT RAISE(ABORT, 'second embedding rejection after first sibling mutation');
                 END",
                second.core.id.as_str(),
                first.core.id.as_str(),
            ))
            .await
            .expect("install late-mutation rollback trigger");

        let err = storage
            .apply_embedding_outcomes(
                &scope,
                vec![rejected_write(&first), rejected_write(&second)],
            )
            .await
            .expect_err("second node update aborts after first sibling mutation");
        assert!(
            err.to_string()
                .contains("second embedding rejection after first sibling mutation"),
            "trigger error proves mutation began: {err:?}"
        );
        storage
            .conn
            .execute_batch("DROP TRIGGER rollback_after_first_embedding_reject")
            .await
            .expect("remove temporary trigger");

        let expected = vec![(s1().value(), None)];
        assert_eq!(
            embedding_windows(&storage, &scope, &first.core.id).await,
            expected
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &second.core.id).await,
            vec![(s1().value(), None)]
        );
        assert!(!raw_rejected_flag(&storage, &scope, &first.core.id).await);
        assert!(!raw_rejected_flag(&storage, &scope, &second.core.id).await);
    }

    /// A driver abort at the second vector insert rolls back the first sibling's
    /// already-written vector and leaves both terminal flags unchanged.
    #[tokio::test]
    async fn batch_rolls_back_after_a_late_sibling_vector_insert_error() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/embed-vector-insert-rollback", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let first = eligible_node(&artifact, "first", s1());
        let second = eligible_node(&artifact, "second", s1());
        apply_nodes(&storage, scope.clone(), vec![first.clone(), second.clone()]).await;

        storage
            .conn
            .execute_batch(&format!(
                "CREATE TRIGGER rollback_after_first_vector_insert
                 BEFORE INSERT ON node_embeddings
                 WHEN NEW.node_id = '{}' AND EXISTS (
                     SELECT 1 FROM node_embeddings
                     WHERE node_id = '{}' AND version_end IS NULL
                 )
                 BEGIN
                     SELECT RAISE(ABORT, 'second vector insert after first sibling write');
                 END",
                second.core.id.as_str(),
                first.core.id.as_str(),
            ))
            .await
            .expect("install late vector-insert rollback trigger");

        let error = storage
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&first, 0), embedded_write(&second, 1)],
            )
            .await
            .expect_err("second vector insert aborts after first sibling write");
        assert!(
            matches!(error, LibsqlError::Backend(_)),
            "trigger must surface as a typed backend/driver error: {error:?}"
        );
        assert!(
            error
                .to_string()
                .contains("second vector insert after first sibling write"),
            "trigger must prove the first sibling vector insert executed: {error:?}"
        );
        storage
            .conn
            .execute_batch("DROP TRIGGER rollback_after_first_vector_insert")
            .await
            .expect("remove temporary trigger");

        assert_eq!(
            embedding_windows(&storage, &scope, &first.core.id).await,
            Vec::new(),
            "first sibling vector window must roll back exactly"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &second.core.id).await,
            Vec::new(),
            "second sibling vector window must remain absent"
        );
        assert!(
            !raw_rejected_flag(&storage, &scope, &first.core.id).await,
            "first sibling rejected flag must stay clear"
        );
        assert!(
            !raw_rejected_flag(&storage, &scope, &second.core.id).await,
            "second sibling rejected flag must stay clear"
        );
    }

    /// A valid sibling first cannot conceal duplicate committed node HEADs;
    /// the corrupt target and every sibling remain untouched.
    #[tokio::test]
    async fn batch_rejects_duplicate_open_node_rows_at_distinct_committed_starts() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/embed-batch-duplicate-node", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let sibling = eligible_node(&artifact, "valid-sibling", s1());
        let target = eligible_node(&artifact, "duplicate-target", s1());
        let duplicate_start = Snapshot::committed(2).expect("committed(2)");
        apply_nodes(
            &storage,
            scope.clone(),
            vec![sibling.clone(), target.clone()],
        )
        .await;
        insert_raw_duplicate_open_node(&storage, &scope, &target.core.id, duplicate_start.value())
            .await;

        let err = storage
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&sibling, 0), rejected_write(&target)],
            )
            .await
            .expect_err("duplicate open node rows reject whole batch");
        assert!(
            matches!(&err, LibsqlError::CasDrift { detail, .. } if detail == "embedding target has multiple open node rows"),
            "duplicate open nodes report their exact drift: {err:?}"
        );
        assert_eq!(
            open_node_starts(&storage, &scope, &target.core.id).await,
            vec![s1().value(), duplicate_start.value()],
            "both corrupt node rows survive unchanged"
        );
        assert!(
            embedding_windows(&storage, &scope, &sibling.core.id)
                .await
                .is_empty()
        );
        assert!(
            embedding_windows(&storage, &scope, &target.core.id)
                .await
                .is_empty()
        );
        assert!(!raw_rejected_flag(&storage, &scope, &sibling.core.id).await);
        assert!(!raw_rejected_flag(&storage, &scope, &target.core.id).await);
    }

    /// A valid sibling first cannot conceal duplicate committed vector HEADs;
    /// neither corrupt vector row nor either sibling's terminal state changes.
    #[tokio::test]
    async fn batch_rejects_duplicate_open_vector_rows_at_distinct_committed_starts() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/embed-batch-duplicate-vector", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let sibling = eligible_node(&artifact, "valid-sibling", s1());
        let target = eligible_node(&artifact, "duplicate-target", s1());
        let duplicate_start = Snapshot::committed(2).expect("committed(2)");
        apply_nodes(
            &storage,
            scope.clone(),
            vec![sibling.clone(), target.clone()],
        )
        .await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&target, 0)])
            .await
            .expect("seed target's valid committed vector head");
        insert_raw_vector_head(&storage, &scope, &target.core.id, duplicate_start.value()).await;

        let err = storage
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&sibling, 1), rejected_write(&target)],
            )
            .await
            .expect_err("duplicate open vector rows reject whole batch");
        assert!(
            matches!(&err, LibsqlError::CasDrift { detail, .. } if detail == "embedding target has multiple open vector rows"),
            "duplicate open vectors report their exact drift: {err:?}"
        );
        assert!(
            embedding_windows(&storage, &scope, &sibling.core.id)
                .await
                .is_empty()
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &target.core.id).await,
            vec![(s1().value(), None), (duplicate_start.value(), None)],
            "both corrupt vector rows survive unchanged"
        );
        assert!(!raw_rejected_flag(&storage, &scope, &sibling.core.id).await);
        assert!(!raw_rejected_flag(&storage, &scope, &target.core.id).await);
    }

    /// Exact committed version/content and structural eligibility are mandatory.
    #[tokio::test]
    async fn batch_gates_exact_open_committed_fingerprint_and_eligibility() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-batch-anchor", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let eligible = eligible_node(&artifact, "eligible", s1());
        let mut ineligible =
            hylla_test_support::fixtures::make_node(&artifact, "ineligible", s1().value());
        ineligible.core.content = None;
        apply_nodes(
            &storage,
            scope.clone(),
            vec![eligible.clone(), ineligible.clone()],
        )
        .await;

        let mut stale = embedded_write(&eligible, 0);
        stale.expected_content_fingerprint =
            hylla_model::content_fingerprint("wrong", "wrong", Some("wrong"), None);
        assert!(matches!(
            storage.apply_embedding_outcomes(&scope, vec![stale]).await,
            Err(LibsqlError::CasDrift { .. })
        ));
        assert!(matches!(
            storage
                .apply_embedding_outcomes(&scope, vec![rejected_write(&ineligible)])
                .await,
            Err(LibsqlError::CasDrift { .. })
        ));
        assert!(scoped_hits(&storage, &scope).await.is_empty());
    }

    /// Dimension validation precedes the transaction, so a bad sibling cannot
    /// leave an earlier target complete.
    #[tokio::test]
    async fn batch_dimension_preflight_is_all_or_none() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-batch-dim", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let a = eligible_node(&artifact, "a", s1());
        let b = eligible_node(&artifact, "b", s1());
        apply_nodes(&storage, scope.clone(), vec![a.clone(), b.clone()]).await;
        let mut bad = embedded_write(&b, 1);
        bad.outcome = EmbeddingOutcome::Embedded(vec![0.0; TEST_DIM + 1]);

        let err = storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&a, 0), bad])
            .await
            .expect_err("bad dimension rejects whole batch");
        assert!(matches!(
            err,
            LibsqlError::EmbeddingDimensionMismatch { .. }
        ));
        assert!(scoped_hits(&storage, &scope).await.is_empty());
        assert!(!rejected_flag(&storage, &scope, &a.core.id).await);
        assert!(!rejected_flag(&storage, &scope, &b.core.id).await);
    }

    /// Non-finite vector coordinates are typed prevalidation failures. A valid
    /// sibling before the bad target proves the complete batch remains zero-write.
    #[tokio::test]
    async fn batch_non_finite_preflight_is_typed_and_zero_write() {
        let cases = [
            ("nan", f32::from_bits(0x7fc0_1234)),
            ("positive-infinity", f32::INFINITY),
            ("negative-infinity", f32::NEG_INFINITY),
        ];
        const INVALID_INDEX: usize = 3;

        for (label, invalid_value) in cases {
            let storage = store().await;
            let artifact =
                ArtifactRef::new(format!("github.com/hylla-io/embed-{label}"), "main").unwrap();
            let scope = Scope::Artifact(artifact.clone());
            let sibling = eligible_node(&artifact, "valid-sibling", s1());
            let target = eligible_node(&artifact, "invalid-target", s1());
            apply_nodes(
                &storage,
                scope.clone(),
                vec![sibling.clone(), target.clone()],
            )
            .await;
            let mut invalid = embedded_write(&target, 1);
            let EmbeddingOutcome::Embedded(embedding) = &mut invalid.outcome else {
                unreachable!("embedded_write always creates Embedded")
            };
            embedding[INVALID_INDEX] = invalid_value;
            embedding[INVALID_INDEX + 2] = f32::NAN;

            let error = storage
                .apply_embedding_outcomes(&scope, vec![embedded_write(&sibling, 0), invalid])
                .await
                .expect_err("non-finite component rejects the complete batch");
            assert!(
                matches!(
                    &error,
                    LibsqlError::EmbeddingNonFinite {
                        node_id,
                        index,
                        bits,
                    } if node_id == &target.core.id
                        && *index == INVALID_INDEX
                        && *bits == invalid_value.to_bits()
                ),
                "{label}: adapter error preserves exact node/index/bits: {error:?}"
            );
            let port_error = StorageError::from(error);
            assert!(
                matches!(
                    port_error,
                    StorageError::EmbeddingNonFinite {
                        ref node_id,
                        index,
                        bits,
                    } if node_id == &target.core.id
                        && index == INVALID_INDEX
                        && bits == invalid_value.to_bits()
                ),
                "{label}: port mapping preserves exact node/index/bits"
            );
            for node in [&sibling, &target] {
                assert_eq!(
                    embedding_windows(&storage, &scope, &node.core.id).await,
                    Vec::new(),
                    "{label}: every sibling remains vector-free"
                );
                assert!(
                    !raw_rejected_flag(&storage, &scope, &node.core.id).await,
                    "{label}: every sibling rejection flag remains clear"
                );
            }
        }
    }

    /// IEEE-754 negative zero is finite and remains a valid vector component.
    #[tokio::test]
    async fn batch_negative_zero_component_is_accepted() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-negative-zero", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let target = eligible_node(&artifact, "target", s1());
        apply_nodes(&storage, scope.clone(), vec![target.clone()]).await;
        let mut write = embedded_write(&target, 0);
        let EmbeddingOutcome::Embedded(embedding) = &mut write.outcome else {
            unreachable!("embedded_write always creates Embedded")
        };
        embedding[3] = -0.0;

        let report = storage
            .apply_embedding_outcomes(&scope, vec![write])
            .await
            .expect("negative zero is finite");
        assert_eq!(report.embedded, 1);
        assert_eq!(
            embedding_windows(&storage, &scope, &target.core.id).await,
            vec![(s1().value(), None)]
        );
        assert!(!raw_rejected_flag(&storage, &scope, &target.core.id).await);
    }

    /// Target drift on one sibling is detected during the preflight phase; no
    /// earlier sibling vector or flag is written.
    #[tokio::test]
    async fn batch_target_drift_rolls_back_all_siblings() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-batch-drift", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let a = eligible_node(&artifact, "a", s1());
        let b = eligible_node(&artifact, "b", s1());
        apply_nodes(&storage, scope.clone(), vec![a.clone(), b.clone()]).await;
        let mut stale = rejected_write(&b);
        stale.expected_version_start = Snapshot::committed(2).expect("v2");

        assert!(matches!(
            storage
                .apply_embedding_outcomes(&scope, vec![embedded_write(&a, 0), stale])
                .await,
            Err(LibsqlError::CasDrift { .. })
        ));
        assert!(scoped_hits(&storage, &scope).await.is_empty());
        assert!(!rejected_flag(&storage, &scope, &a.core.id).await);
        assert!(!rejected_flag(&storage, &scope, &b.core.id).await);
    }

    /// Same-snapshot vector→reject deletes the vector; reject→vector recreates it
    /// and clears the flag. Both orders remain XOR coherent.
    #[tokio::test]
    async fn same_snapshot_vector_and_reject_orders_are_xor_coherent() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-batch-xor", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let node = eligible_node(&artifact, "target", s1());
        apply_nodes(&storage, scope.clone(), vec![node.clone()]).await;

        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&node, 0)])
            .await
            .expect("vector");
        storage
            .apply_embedding_outcomes(&scope, vec![rejected_write(&node)])
            .await
            .expect("reject");
        assert!(rejected_flag(&storage, &scope, &node.core.id).await);
        assert!(scoped_hits(&storage, &scope).await.is_empty());

        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&node, 0)])
            .await
            .expect("vector after reject");
        assert!(!rejected_flag(&storage, &scope, &node.core.id).await);
        assert_eq!(scoped_hits(&storage, &scope).await.len(), 1);
    }

    /// Rejecting a later exact node closes, rather than deletes, the older
    /// vector window and leaves no HEAD vector.
    #[tokio::test]
    async fn later_reject_closes_prior_vector_history() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-batch-history", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let v1 = eligible_node(&artifact, "target", Snapshot::committed(1).expect("v1"));
        apply_nodes(&storage, scope.clone(), vec![v1.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&v1, 0)])
            .await
            .expect("v1 vector");

        let v2 = eligible_node(&artifact, "target", Snapshot::committed(2).expect("v2"));
        apply_nodes(&storage, scope.clone(), vec![v2.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![rejected_write(&v2)])
            .await
            .expect("v2 reject");

        assert_eq!(
            embedding_windows(&storage, &scope, &v2.core.id).await,
            vec![(
                Snapshot::committed(1).expect("v1").value(),
                Some(Snapshot::committed(2).expect("v2").value())
            )]
        );
        assert!(rejected_flag(&storage, &scope, &v2.core.id).await);
        assert!(scoped_hits(&storage, &scope).await.is_empty());
    }

    /// A newer vector HEAD makes an older target stale and rejects without
    /// touching either the vector or node flag.
    #[tokio::test]
    async fn newer_vector_head_rejects_stale_target_zero_write() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-batch-newer", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let node = eligible_node(&artifact, "target", s1());
        apply_nodes(&storage, scope.clone(), vec![node.clone()]).await;
        let v2 = Snapshot::committed(2).expect("v2");
        storage
            .upsert_node_embedding(&scope, &node.core.id, v2, &[1.0; TEST_DIM])
            .await
            .expect("test-only seed of newer vector");

        assert!(matches!(
            storage
                .apply_embedding_outcomes(&scope, vec![rejected_write(&node)])
                .await,
            Err(LibsqlError::CasDrift { .. })
        ));
        assert_eq!(
            embedding_windows(&storage, &scope, &node.core.id).await,
            vec![(v2.value(), None)]
        );
        assert!(!rejected_flag(&storage, &scope, &node.core.id).await);
    }

    /// Two independently opened handles (distinct database connections) may
    /// race terminal outcomes. SQLite either serializes both or fails one loud
    /// on lock contention; every committed terminal state remains XOR coherent.
    /// This does not exercise or close AF17's unsupported cloned-single-
    /// connection concurrent-multiwriter shape.
    #[tokio::test]
    async fn two_handle_vector_reject_race_never_leaves_vector_and_reject() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("embed-outcome-race.db");
        let a = LibsqlStorage::open_local(&path).await.expect("open a");
        let b = LibsqlStorage::open_local(&path).await.expect("open b");
        for storage in [&a, &b] {
            storage
                .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).unwrap())
                .expect("configure");
        }
        a.ensure_schema().await.expect("schema a");
        b.ensure_schema().await.expect("schema b");
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-batch-race", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let node = eligible_node(&artifact, "target", s1());
        apply_nodes(&a, scope.clone(), vec![node.clone()]).await;

        let (vector_result, reject_result) = tokio::join!(
            a.apply_embedding_outcomes(&scope, vec![embedded_write(&node, 0)]),
            b.apply_embedding_outcomes(&scope, vec![rejected_write(&node)])
        );
        assert!(
            vector_result.is_ok() || reject_result.is_ok(),
            "at least one complete outcome must commit"
        );
        let rejected = rejected_flag(&a, &scope, &node.core.id).await;
        let has_vector = !scoped_hits(&a, &scope).await.is_empty();
        assert_ne!(
            rejected, has_vector,
            "durable state is exactly vector XOR rejected"
        );
    }

    /// Committed structural eviction closes vector history at the exact node
    /// close snapshot. Re-add at c3 opens fresh history without fabricating a
    /// c2→c3 row, and the closed vector is absent from HEAD `top_k`.
    #[tokio::test]
    async fn structural_eviction_closes_raw_vector_history_and_preserves_readd_gap() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-eviction-gap", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");
        let victim = located_eligible_node(&artifact, "victim", c1, "src/victim.rs");
        apply_nodes(&storage, scope.clone(), vec![victim.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&victim, 0)])
            .await
            .expect("seed victim embedding");
        assert_eq!(scoped_hits(&storage, &scope).await[0].id, victim.core.id);

        storage
            .apply(eviction_changeset(&artifact, "src/victim.rs", c2))
            .await
            .expect("evict victim at c2");
        assert_eq!(
            embedding_windows(&storage, &scope, &victim.core.id).await,
            vec![(c1.value(), Some(c2.value()))],
            "durable vector window closes at the structural node close"
        );
        assert!(
            scoped_hits(&storage, &scope).await.is_empty(),
            "closed victim vector is absent from HEAD top_k"
        );

        let readded = located_eligible_node(&artifact, "victim", c3, "src/victim.rs");
        apply_nodes(&storage, scope.clone(), vec![readded.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&readded, 1)])
            .await
            .expect("embed re-added victim");
        assert_eq!(
            embedding_windows(&storage, &scope, &victim.core.id).await,
            vec![(c1.value(), Some(c2.value())), (c3.value(), None)],
            "history is [c1,c2), no row over [c2,c3), then [c3,HEAD)"
        );
    }

    /// Vectorless stores remain valid: eviction probes physical table absence
    /// and commits the ordinary structural change without requiring capability.
    #[tokio::test]
    async fn structural_eviction_succeeds_when_vector_table_is_absent() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure graph schema");
        let artifact = ArtifactRef::new("github.com/hylla-io/vectorless-eviction", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let victim = located_eligible_node(&artifact, "victim", c1, "src/victim.rs");
        apply_nodes(&storage, scope.clone(), vec![victim.clone()]).await;

        storage
            .apply(eviction_changeset(&artifact, "src/victim.rs", c2))
            .await
            .expect("vector-table-absent eviction succeeds");
        assert!(
            storage.get_node(&scope, &victim.core.id).await.is_err(),
            "victim is structurally retired"
        );
        let mut rows = storage
            .conn
            .query(
                "SELECT 1 FROM sqlite_master
                 WHERE type = 'table' AND name = 'node_embeddings'",
                (),
            )
            .await
            .expect("physical table probe");
        assert!(rows.next().await.expect("probe row").is_none());
    }

    /// A vector opened exactly at the structural close snapshot is removed,
    /// never retained as a zero-width `[c2,c2)` history row.
    #[tokio::test]
    async fn structural_eviction_deletes_same_start_open_embedding() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/vector-eviction-same-start", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let victim = located_eligible_node(&artifact, "victim", c1, "src/victim.rs");
        apply_nodes(&storage, scope.clone(), vec![victim.clone()]).await;
        storage
            .upsert_node_embedding(&scope, &victim.core.id, c2, &[1.0; TEST_DIM])
            .await
            .expect("seed same-start vector");

        storage
            .apply(eviction_changeset(&artifact, "src/victim.rs", c2))
            .await
            .expect("same-start eviction");
        assert!(
            embedding_windows(&storage, &scope, &victim.core.id)
                .await
                .is_empty(),
            "same-start open vector is deleted rather than closed to zero width"
        );
    }

    /// A future vector head is corruption relative to the structural close.
    /// The loud failure rolls back the already-executed node close and marker
    /// insert from the same ordinary transaction.
    #[tokio::test]
    async fn structural_eviction_rejects_future_embedding_and_rolls_back_graph_write() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/vector-eviction-future", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");
        let victim = located_eligible_node(&artifact, "victim", c1, "src/victim.rs");
        let marker = eligible_node(&artifact, "eviction-marker", c2);
        apply_nodes(&storage, scope.clone(), vec![victim.clone()]).await;
        storage
            .upsert_node_embedding(&scope, &victim.core.id, c3, &[1.0; TEST_DIM])
            .await
            .expect("seed future vector head");

        let error = storage
            .apply(eviction_changeset(&artifact, "src/victim.rs", c2))
            .await
            .expect_err("future vector head must fail loud");
        assert!(
            matches!(&error, LibsqlError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if id == &victim.core.id && detail.contains("future open embedding row")),
            "future vector drift names the exact victim: {error:?}"
        );
        assert!(
            storage.get_node(&scope, &victim.core.id).await.is_ok(),
            "victim node close rolled back"
        );
        assert!(
            storage.get_node(&scope, &marker.core.id).await.is_err(),
            "eviction marker insert rolled back"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &victim.core.id).await,
            vec![(c3.value(), None)],
            "future vector remains byte-logically unchanged"
        );
    }

    /// Duplicate open vector rows fail loud and roll back the ordinary graph
    /// eviction; neither corrupt row is normalized or silently selected.
    #[tokio::test]
    async fn structural_eviction_rejects_multiple_open_embeddings_without_writes() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/vector-eviction-duplicate", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");
        let victim = located_eligible_node(&artifact, "victim", c1, "src/victim.rs");
        apply_nodes(&storage, scope.clone(), vec![victim.clone()]).await;
        storage
            .upsert_node_embedding(&scope, &victim.core.id, c1, &[1.0; TEST_DIM])
            .await
            .expect("seed first open vector");
        insert_raw_vector_head(&storage, &scope, &victim.core.id, c2.value()).await;

        let error = storage
            .apply(eviction_changeset(&artifact, "src/victim.rs", c3))
            .await
            .expect_err("multiple opens must fail loud");
        assert!(
            matches!(&error, LibsqlError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if id == &victim.core.id && detail.contains("multiple open embedding rows")),
            "duplicate-open drift names the exact victim: {error:?}"
        );
        assert!(storage.get_node(&scope, &victim.core.id).await.is_ok());
        assert_eq!(
            embedding_windows(&storage, &scope, &victim.core.id).await,
            vec![(c1.value(), None), (c2.value(), None)],
            "both corrupt opens survive the rolled-back eviction unchanged"
        );
    }

    /// Physical history, not the mutating handle's configured capability,
    /// controls retirement: an unconfigured second handle closes the vector
    /// table created and populated by the configured first handle.
    #[tokio::test]
    async fn unconfigured_handle_still_closes_existing_physical_vector_history() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("physical-vector-eviction.db");
        let configured = LibsqlStorage::open_local(&path).await.expect("configured");
        configured
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("dim"))
            .expect("configure");
        configured.ensure_schema().await.expect("schema");
        let unconfigured = LibsqlStorage::open_local(&path)
            .await
            .expect("unconfigured");
        let artifact =
            ArtifactRef::new("github.com/hylla-io/physical-vector-eviction", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let victim = located_eligible_node(&artifact, "victim", c1, "src/victim.rs");
        apply_nodes(&configured, scope.clone(), vec![victim.clone()]).await;
        configured
            .apply_embedding_outcomes(&scope, vec![embedded_write(&victim, 0)])
            .await
            .expect("seed configured vector");

        unconfigured
            .apply(eviction_changeset(&artifact, "src/victim.rs", c2))
            .await
            .expect("unconfigured handle closes physical history");
        assert_eq!(
            embedding_windows(&configured, &scope, &victim.core.id).await,
            vec![(c1.value(), Some(c2.value()))]
        );
        assert!(scoped_hits(&configured, &scope).await.is_empty());
    }

    /// A physical vector table holding ONLY sound rows: every embedding sits
    /// under a node open at HEAD, so the sweep's orphan set is empty.
    async fn store_with_no_orphan_embeddings(artifact: &ArtifactRef) -> LibsqlStorage {
        let storage = store().await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = located_eligible_node(artifact, "sound", s1(), "src/sound.rs");
        apply_nodes(&storage, scope.clone(), vec![sound.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&sound, 0)])
            .await
            .expect("seed sound embedding");
        storage
    }

    /// Inserts an OPEN `nodes` row DIRECTLY in `tx`.
    async fn insert_open_node_raw(tx: &Transaction, scope: &Scope, id: &NodeId, start: i64) {
        let (sk, aid, br) = scope_columns(scope);
        tx.execute(
            "INSERT INTO nodes
                (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end)
             VALUES (?1, ?2, ?3, ?4, 'fn', 'marker', ?5, NULL)",
            (sk, aid, br, id.as_str(), start),
        )
        .await
        .expect("open node insert");
    }

    /// Inserts an open marker node DIRECTLY in `tx`, so a rolled-back
    /// transaction is provable by the marker's absence afterwards.
    async fn insert_marker(tx: &Transaction, scope: &Scope, id: &NodeId) {
        insert_open_node_raw(tx, scope, id, s1().value()).await;
    }

    /// Every stored `(version_start, version_end)` embedding window for `id`,
    /// read INSIDE `tx` so an uncommitted sweep's effect is observable.
    async fn embedding_windows_in_tx(
        tx: &Transaction,
        scope: &Scope,
        id: &NodeId,
    ) -> Vec<(i64, Option<i64>)> {
        let (sk, aid, br) = scope_columns(scope);
        let mut rows = tx
            .query(
                "SELECT version_start, version_end FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                 ORDER BY version_start",
                (sk, aid, br, id.as_str()),
            )
            .await
            .expect("embedding window query");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("embedding window row") {
            out.push((
                row.get::<i64>(0).expect("version_start"),
                row.get::<Option<i64>>(1).expect("version_end"),
            ));
        }
        out
    }

    async fn open_marker_exists(storage: &LibsqlStorage, scope: &Scope, id: &NodeId) -> bool {
        !open_node_starts(storage, scope, id).await.is_empty()
    }

    /// Closes the sole `nodes` row for `id` at a RAW endpoint no committed
    /// write path can mint, leaving its embedding row open. Direct SQL because
    /// the point is an endpoint the domain types refuse.
    async fn close_node_raw(tx: &Transaction, scope: &Scope, id: &NodeId, version_end: i64) {
        let (sk, aid, br) = scope_columns(scope);
        let changed = tx
            .execute(
                "UPDATE nodes SET version_end = ?5
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND version_end IS NULL",
                (sk, aid, br, id.as_str(), version_end),
            )
            .await
            .expect("raw node close");
        assert_eq!(changed, 1, "exactly one open node row closed");
    }

    /// Deletes every `nodes` row for `id` DIRECTLY in `tx`. The vector schema
    /// carries no foreign key, so an embedding whose identity has no history at
    /// all is a real reachable state rather than a hypothetical.
    async fn delete_node_rows_raw(tx: &Transaction, scope: &Scope, id: &NodeId) {
        let (sk, aid, br) = scope_columns(scope);
        tx.execute(
            "DELETE FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4",
            (sk, aid, br, id.as_str()),
        )
        .await
        .expect("raw node delete");
    }

    /// Moves the sole open embedding row for `id` to `start`, so a fixture can
    /// place an embedding in a generation later than the one it was minted in.
    async fn rewrite_open_embedding_start(
        tx: &Transaction,
        scope: &Scope,
        id: &NodeId,
        start: i64,
    ) {
        let (sk, aid, br) = scope_columns(scope);
        let changed = tx
            .execute(
                "UPDATE node_embeddings SET version_start = ?5
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND version_end IS NULL",
                (sk, aid, br, id.as_str(), start),
            )
            .await
            .expect("raw embedding start rewrite");
        assert_eq!(changed, 1, "exactly one open embedding row moved");
    }

    /// THE GENERATION ORACLE: an identity CLOSED, REOPENED and CLOSED AGAIN
    /// retires a first-generation embedding at ITS OWN bounding close, not at
    /// the identity's latest one. An endpoint reduced over the identity's whole
    /// history leaves the stale vector valid across the reopened generation.
    #[tokio::test]
    async fn a_first_generation_embedding_retires_at_its_own_bounding_close() {
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-generation", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let (sk, aid, br) = scope_columns(&scope);
        let s2 = Snapshot::committed(2).expect("committed(2)");
        let s3 = Snapshot::committed(3).expect("committed(3)");
        let s4 = Snapshot::committed(4).expect("committed(4)");

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        close_node_raw(&tx, &scope, &sound, s2.value()).await;
        insert_open_node_raw(&tx, &scope, &sound, s3.value()).await;
        close_node_raw(&tx, &scope, &sound, s4.value()).await;
        let swept = sweep_orphan_embedding_windows(&tx, sk, aid, br)
            .await
            .expect("a bounded first-generation embedding is this sweep's work");
        let windows = embedding_windows_in_tx(&tx, &scope, &sound).await;
        drop(tx);

        assert_eq!(swept, 1, "the stale generation-1 embedding is retired");
        assert_eq!(
            windows,
            vec![(s1().value(), Some(s2.value()))],
            "the endpoint is the embedding's OWN bounding close, never the identity's latest"
        );
    }

    /// The live generation is protected at GENERATION level: an embedding whose
    /// bounding window is still OPEN is not an orphan, so it survives even
    /// though its identity's history also holds a closed window.
    #[tokio::test]
    async fn a_live_generation_embedding_survives_the_sweep() {
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-live-gen", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let (sk, aid, br) = scope_columns(&scope);
        let s2 = Snapshot::committed(2).expect("committed(2)");
        let s3 = Snapshot::committed(3).expect("committed(3)");

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        close_node_raw(&tx, &scope, &sound, s2.value()).await;
        insert_open_node_raw(&tx, &scope, &sound, s3.value()).await;
        rewrite_open_embedding_start(&tx, &scope, &sound, s3.value()).await;
        let swept = sweep_orphan_embedding_windows(&tx, sk, aid, br)
            .await
            .expect("a live generation is not an orphan");
        let windows = embedding_windows_in_tx(&tx, &scope, &sound).await;
        drop(tx);

        assert_eq!(swept, 0, "no row retired behind a live generation");
        assert_eq!(
            windows,
            vec![(s3.value(), None)],
            "OVER-SWEEP: the live generation's embedding window was retired"
        );
    }

    /// An open embedding row no node window bounds fails LOUD. An inner join
    /// drops it instead, the sweep reports success, and the row stays visible at
    /// HEAD forever — silently, which is the worse of the two failures.
    #[tokio::test]
    async fn an_embedding_with_no_bounding_node_window_fails_loud() {
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-unparented", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let (sk, aid, br) = scope_columns(&scope);

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        delete_node_rows_raw(&tx, &scope, &sound).await;
        let error = sweep_orphan_embedding_windows(&tx, sk, aid, br)
            .await
            .expect_err("an unparented embedding row must fail loud");
        drop(tx);

        assert!(
            matches!(&error, LibsqlError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if *id == sound && detail.contains("no node window containing")),
            "an unparented row is a typed per-node CasDrift: {error:?}"
        );
    }

    /// A NEGATIVE bounding close is corruption this crate refuses to propagate:
    /// it fails loud instead of becoming a durable `version_end`.
    #[tokio::test]
    async fn a_negative_bounding_close_fails_loud_rather_than_becoming_a_version_end() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-empty-negative", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let (sk, aid, br) = scope_columns(&scope);

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        close_node_raw(&tx, &scope, &sound, -1).await;
        let error = sweep_orphan_embedding_windows(&tx, sk, aid, br)
            .await
            .expect_err("a corrupt endpoint must fail loud");
        let windows = embedding_windows_in_tx(&tx, &scope, &sound).await;
        drop(tx);

        assert!(
            matches!(&error, LibsqlError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if *id == sound && detail.contains("corrupt")),
            "a negative bounding close is a typed per-node CasDrift: {error:?}"
        );
        assert_eq!(
            windows,
            vec![(s1().value(), None)],
            "the embedding window stays open rather than carrying a negative endpoint"
        );
    }

    /// Same arm, GDD working-band endpoint: durable embedding history is never
    /// retired at an overlay snapshot, whose promote/reconcile lifecycle owns
    /// that state.
    #[tokio::test]
    async fn a_working_band_node_close_endpoint_never_becomes_a_version_end() {
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-empty-working", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let (sk, aid, br) = scope_columns(&scope);

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        let working = Snapshot::working(1, 1).expect("working band");
        close_node_raw(&tx, &scope, &sound, working.value()).await;
        let swept = sweep_orphan_embedding_windows(&tx, sk, aid, br)
            .await
            .expect("a working-band overlay close is not this sweep's work");
        let windows = embedding_windows_in_tx(&tx, &scope, &sound).await;
        drop(tx);

        assert_eq!(swept, 0, "no row retired at a working-band endpoint");
        assert_eq!(
            windows,
            vec![(s1().value(), None)],
            "the embedding window stays open rather than carrying an overlay endpoint"
        );
    }

    /// An identity CLOSED and then REOPENED is live at HEAD, but its
    /// PRIOR-generation embedding is not: `top_k` filters the EMBEDDING window,
    /// so leaving that row open serves generation-1 content for a node whose
    /// current generation is later. Liveness is a property of the generation the
    /// embedding belongs to, never of the identity as a whole.
    #[tokio::test]
    async fn a_reopened_identity_retires_its_stale_prior_generation_embedding() {
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-reopened", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let (sk, aid, br) = scope_columns(&scope);
        let reopen = Snapshot::committed(2).expect("committed(2)");

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        close_node_raw(&tx, &scope, &sound, reopen.value()).await;
        insert_open_node_raw(&tx, &scope, &sound, reopen.value()).await;
        let swept = sweep_orphan_embedding_windows(&tx, sk, aid, br)
            .await
            .expect("a bounded prior generation is this sweep's work");
        let windows = embedding_windows_in_tx(&tx, &scope, &sound).await;
        drop(tx);

        assert_eq!(swept, 1, "the stale prior-generation embedding is retired");
        assert_eq!(
            windows,
            vec![(s1().value(), Some(reopen.value()))],
            "the stale generation retires at the close that ended it"
        );
    }

    /// ROUTE-LEVEL over-sweep observer, through the public plain `apply` path:
    /// a batch closing one identity must leave an unrelated LIVE identity's
    /// embedding open and still recallable at HEAD. Separate from the in-module
    /// sweep tests so the property does not rest on a single assertion.
    #[tokio::test]
    async fn plain_apply_close_leaves_a_live_identity_embedding_open() {
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-route-oversweep", "main")
            .expect("artifact");
        let storage = store().await;
        let scope = Scope::Artifact(artifact.clone());
        let live = located_eligible_node(&artifact, "live", s1(), "src/live.rs");
        let doomed = located_eligible_node(&artifact, "doomed", s1(), "src/doomed.rs");
        apply_nodes(&storage, scope.clone(), vec![live.clone(), doomed.clone()]).await;
        storage
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&live, 0), embedded_write(&doomed, 1)],
            )
            .await
            .expect("seed both embeddings");

        let c2 = Snapshot::committed(2).expect("c2");
        storage
            .apply(eviction_changeset(&artifact, "src/doomed.rs", c2))
            .await
            .expect("plain apply closes the doomed identity");

        assert_eq!(
            embedding_windows(&storage, &scope, &live.core.id).await,
            vec![(s1().value(), None)],
            "OVER-SWEEP: a live identity's embedding was retired by an unrelated close"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &doomed.core.id).await,
            vec![(s1().value(), Some(c2.value()))],
            "the closed identity's embedding retires at its own close"
        );
        let hits = scoped_hits(&storage, &scope).await;
        assert!(
            hits.iter().any(|hit| hit.id == live.core.id),
            "OVER-SWEEP: the live identity left HEAD recall: {hits:?}"
        );
    }

    /// The open-vector-head preflight selects `version_end IS NULL`, so a CLOSED
    /// embedding window leaves the head `None` and the write inserts a fresh
    /// window unconditionally. What bounds that insert is NOT a vector-side
    /// guard: its snapshot is pinned to the node identity's OPEN window start,
    /// and `nodes` refuses a window landing inside that identity's own closed
    /// history. So every snapshot at which the insert could overlap a closed
    /// embedding window is a snapshot the node cannot be open at, and the arm is
    /// reachable only where it abuts. Asserted through the production `apply`
    /// route, since the bound lives in the node table rather than here.
    #[tokio::test]
    async fn a_closed_embedding_window_cannot_be_overlapped_through_the_apply_route() {
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-closed-overlap", "main")
            .expect("artifact");
        let storage = store().await;
        let scope = Scope::Artifact(artifact.clone());
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");

        let node = located_eligible_node(&artifact, "target", s1(), "src/target.rs");
        apply_nodes(&storage, scope.clone(), vec![node.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&node, 0)])
            .await
            .expect("seed the first embedding generation");
        storage
            .apply(eviction_changeset(&artifact, "src/target.rs", c3))
            .await
            .expect("the evict retires the embedding window");
        assert_eq!(
            embedding_windows(&storage, &scope, &node.core.id).await,
            vec![(s1().value(), Some(c3.value()))],
            "the evict must leave one CLOSED window and NO open head"
        );

        // The overlapping insert needs the node OPEN strictly inside [s1,c3).
        let outcome = storage
            .apply(hylla_test_support::fixtures::make_changeset(
                scope.clone(),
                vec![located_eligible_node(
                    &artifact,
                    "target",
                    c2,
                    "src/target.rs",
                )],
            ))
            .await;
        assert_eq!(
            embedding_windows(&storage, &scope, &node.core.id).await,
            vec![(s1().value(), Some(c3.value()))],
            "the refused apply must mint no embedding row"
        );
        let err = outcome.expect_err("re-opening inside the closed window must be refused");
        assert!(
            matches!(&err, LibsqlError::CasDrift { id, cause: CasDriftCause::WindowOverlap, detail }
                if *id == node.core.id
                    && detail.contains(&format!("[{},HEAD)", c2.value()))
                    && detail.contains(&format!("[{},{})", s1().value(), c3.value()))),
            "typed refusal naming the identity and BOTH node windows, got {err:?}"
        );

        // Re-opening at exactly the close is the EARLIEST legal start, so the
        // `None` arm's insert can only ever abut. Ordinary re-embedding stays
        // accepted; a guard that refused it would be worse than the overlap.
        let reopened = located_eligible_node(&artifact, "target", c3, "src/target.rs");
        apply_nodes(&storage, scope.clone(), vec![reopened.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&reopened, 1)])
            .await
            .expect("the None arm re-embeds an identity whose history is closed");
        assert_eq!(
            embedding_windows(&storage, &scope, &node.core.id).await,
            vec![(s1().value(), Some(c3.value())), (c3.value(), None)],
            "half-open windows ABUT at the close; the two generations never overlap"
        );
    }

    /// Overlapping node windows multiply ONE embedding into several candidate
    /// generations, one reaching the live-generation skip and another the
    /// retirement update — the same row classified live and retired, committed
    /// silently. Picking among them is what makes that silent, so the sweep
    /// refuses: an overlap means the forward-only window invariant is already
    /// broken upstream.
    #[tokio::test]
    async fn an_embedding_inside_two_node_windows_fails_loud_rather_than_being_picked() {
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-overlap", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let (sk, aid, br) = scope_columns(&scope);
        let s3 = Snapshot::committed(3).expect("committed(3)");
        let s4 = Snapshot::committed(4).expect("committed(4)");

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        // CLOSED [s1,s4) plus OPEN [s3,HEAD), both containing an embedding at
        // s3. Seeded by direct SQL because the `nodes` primary key forbids
        // duplicate STARTS and permits overlapping WINDOWS.
        close_node_raw(&tx, &scope, &sound, s4.value()).await;
        insert_open_node_raw(&tx, &scope, &sound, s3.value()).await;
        rewrite_open_embedding_start(&tx, &scope, &sound, s3.value()).await;
        let error = sweep_orphan_embedding_windows(&tx, sk, aid, br)
            .await
            .expect_err("an embedding inside two node windows must fail loud");
        let windows = embedding_windows_in_tx(&tx, &scope, &sound).await;
        drop(tx);

        assert!(
            matches!(&error, LibsqlError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if *id == sound
                    && detail.contains("more than one node window")
                    && detail.contains(&format!("[{},{})", s1().value(), s4.value()))
                    && detail.contains(&format!("[{},HEAD)", s3.value()))),
            "overlap is a typed per-node CasDrift naming both windows: {error:?}"
        );
        assert_eq!(
            windows,
            vec![(s3.value(), None)],
            "the refusal stamps no endpoint on a multiplied row"
        );
    }

    /// TWO multiplied embeddings, whose duplicate matches INTERLEAVE under any
    /// row order that does not group by identity first. The one-embedding case
    /// above cannot see this: its two matches are the only rows, so they are
    /// adjacent under every ordering. Detection must therefore key on the
    /// embedding row's identity rather than on the previous row.
    #[tokio::test]
    async fn two_multiplied_embeddings_fail_loud_however_their_matches_are_ordered() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-overlap-interleaved", "main").unwrap();
        let storage = store().await;
        let scope = Scope::Artifact(artifact.clone());
        let (sk, aid, br) = scope_columns(&scope);
        let s3 = Snapshot::committed(3).expect("committed(3)");
        let s4 = Snapshot::committed(4).expect("committed(4)");

        let alpha = located_eligible_node(&artifact, "alpha", s1(), "src/alpha.rs");
        let beta = located_eligible_node(&artifact, "beta", s1(), "src/beta.rs");
        apply_nodes(&storage, scope.clone(), vec![alpha.clone(), beta.clone()]).await;
        storage
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&alpha, 0), embedded_write(&beta, 1)],
            )
            .await
            .expect("seed both embeddings");

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        // Both identities get CLOSED [s1,s4) plus OPEN [s3,HEAD) around an
        // embedding at s3, so each is multiplied and the four candidate rows
        // interleave whenever the ordering leads with a window key.
        for id in [&alpha.core.id, &beta.core.id] {
            close_node_raw(&tx, &scope, id, s4.value()).await;
            insert_open_node_raw(&tx, &scope, id, s3.value()).await;
            rewrite_open_embedding_start(&tx, &scope, id, s3.value()).await;
        }
        let outcome = sweep_orphan_embedding_windows(&tx, sk, aid, br).await;
        // Read the swept state BEFORE unwrapping, so a detection that processes
        // the multiplied rows as distinct is observed by the WINDOW assertion
        // rather than only by an `expect_err` panic that never reaches it.
        let alpha_windows = embedding_windows_in_tx(&tx, &scope, &alpha.core.id).await;
        let beta_windows = embedding_windows_in_tx(&tx, &scope, &beta.core.id).await;
        drop(tx);

        assert_eq!(
            (alpha_windows, beta_windows),
            (vec![(s3.value(), None)], vec![(s3.value(), None)]),
            "a multiplied row was stamped with an endpoint instead of refused"
        );
        let error = outcome.expect_err("two multiplied embeddings must fail loud, not be swept");
        assert!(
            matches!(&error, LibsqlError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if (*id == alpha.core.id || *id == beta.core.id)
                    && detail.contains("more than one node window")
                    && detail.contains(&format!("[{},{})", s1().value(), s4.value()))
                    && detail.contains(&format!("[{},HEAD)", s3.value()))),
            "an interleaved multiplication is a typed CasDrift naming both windows: {error:?}"
        );
    }

    /// A REOPENED identity is live at HEAD yet has ZERO open embedding rows once
    /// its stale prior generation retires, so it is ABSENT from recall until it
    /// is re-embedded. Serving generation-1 content under a live identity is the
    /// worse failure, so absence is the wanted consequence — asserted here so a
    /// change that makes such an identity silently reappear is caught.
    #[tokio::test]
    async fn a_reopened_identity_leaves_head_recall_until_it_is_re_embedded() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-reopened-recall", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let (sk, aid, br) = scope_columns(&scope);
        let reopen = Snapshot::committed(2).expect("committed(2)");

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        close_node_raw(&tx, &scope, &sound, reopen.value()).await;
        insert_open_node_raw(&tx, &scope, &sound, reopen.value()).await;
        let swept = sweep_orphan_embedding_windows(&tx, sk, aid, br)
            .await
            .expect("a bounded prior generation is this sweep's work");
        tx.commit().await.expect("commit the retirement");

        assert_eq!(swept, 1, "the stale prior-generation embedding is retired");
        assert!(
            !open_node_starts(&storage, &scope, &sound).await.is_empty(),
            "the reopened identity is live at HEAD"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &sound).await,
            vec![(s1().value(), Some(reopen.value()))],
            "no open embedding row survives the reopen"
        );
        let hits = scoped_hits(&storage, &scope).await;
        assert!(
            !hits.iter().any(|hit| hit.id == sound),
            "a live identity with no open embedding must stay OUT of HEAD recall \
             rather than reappear carrying stale content: {hits:?}"
        );
    }

    /// An embedding opened AFTER its own node's close sits in no node window at
    /// all, so it is refused loud per node rather than stamped with an endpoint
    /// that precedes its own start.
    #[tokio::test]
    async fn an_orphan_opening_after_its_own_node_close_is_typed_drift() {
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-drift", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let marker = NodeIdBuilder::new(&artifact).segment("marker").build();
        let (sk, aid, br) = scope_columns(&scope);

        let tx = storage
            .conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("tx");
        insert_marker(&tx, &scope, &marker).await;
        close_node_raw(&tx, &scope, &sound, s1().value() - 1).await;
        let error = sweep_orphan_embedding_windows(&tx, sk, aid, br)
            .await
            .expect_err("an embedding open after its node close must fail loud");
        drop(tx);

        assert!(
            matches!(&error, LibsqlError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if *id == sound && detail.contains("no node window containing")),
            "backwards window is a typed per-node CasDrift: {error:?}"
        );
        assert!(
            !open_marker_exists(&storage, &scope, &marker).await,
            "the caller's transaction rolled back"
        );
    }

    /// Content-bearing, located node that also carries an accepted summary.
    fn summarized_node(
        artifact: &ArtifactRef,
        segment: &str,
        snapshot: Snapshot,
        file_path: &str,
        summary: &str,
    ) -> hylla_model::Node {
        let mut node = located_eligible_node(artifact, segment, snapshot, file_path);
        node.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test-summarizer@1.0.0".into(),
            algo_version: "1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: summary.to_string(),
        });
        node
    }

    fn facet_write(
        node: &hylla_model::Node,
        facet: EmbeddingFacet,
        embedding: Vec<f32>,
    ) -> EmbeddingWrite {
        EmbeddingWrite {
            node_id: node.core.id.clone(),
            facet,
            expected_version_start: node.version.version_start,
            expected_content_fingerprint: node.core.content_fingerprint(),
            outcome: EmbeddingOutcome::Embedded(embedding),
        }
    }

    fn axis(index: usize) -> Vec<f32> {
        let mut embedding = vec![0.0_f32; TEST_DIM];
        embedding[index] = 1.0;
        embedding
    }

    /// Every stored window for one identity, facet first, read raw.
    async fn facet_windows(
        storage: &LibsqlStorage,
        scope: &Scope,
        id: &NodeId,
    ) -> Vec<(String, i64, Option<i64>)> {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut rows = storage
            .conn
            .query(
                "SELECT facet, version_start, version_end FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                 ORDER BY facet, version_start",
                (scope_kind, artifact_id, branch, id.as_str()),
            )
            .await
            .expect("facet windows");
        let mut windows = Vec::new();
        while let Some(row) = rows.next().await.expect("facet window row") {
            windows.push((
                row.get(0).expect("facet"),
                row.get(1).expect("version_start"),
                row.get(2).expect("version_end"),
            ));
        }
        windows
    }

    async fn nearest(storage: &LibsqlStorage, scope: &Scope, query: &[f32]) -> Vec<SearchHit> {
        storage
            .top_k(query, NonZeroU32::new(8).expect("8"), Some(scope))
            .await
            .expect("top_k")
    }

    /// One function-level node holds a content AND a summary vector: both land
    /// in one batch, each is recalled as its own facet, retiring the content
    /// facet leaves the summary facet open, and deleting the node retires both.
    #[tokio::test]
    async fn function_node_holds_content_and_summary_vectors_independently() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-facets", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let c1 = Snapshot::committed(1).expect("c1");
        let c2 = Snapshot::committed(2).expect("c2");
        let c3 = Snapshot::committed(3).expect("c3");
        let content = EmbeddingFacet::Content.as_str().to_string();
        let summary = EmbeddingFacet::Summary.as_str().to_string();

        let first = summarized_node(&artifact, "unit", c1, "src/unit.rs", "first summary");
        let id = first.core.id.clone();
        apply_nodes(&storage, scope.clone(), vec![first.clone()]).await;
        let report = storage
            .apply_embedding_outcomes(
                &scope,
                vec![
                    facet_write(&first, EmbeddingFacet::Content, axis(0)),
                    facet_write(&first, EmbeddingFacet::Summary, axis(1)),
                ],
            )
            .await
            .expect("both facets of one node land in one batch");
        assert_eq!(report.embedded, 2);
        assert_eq!(
            facet_windows(&storage, &scope, &id).await,
            vec![
                (content.clone(), c1.value(), None),
                (summary.clone(), c1.value(), None),
            ],
            "one open window per facet"
        );
        let by_content = nearest(&storage, &scope, &axis(0)).await;
        assert_eq!(by_content.len(), 1);
        assert_eq!(by_content[0].id, id);
        assert_eq!(by_content[0].matched_facet, Some(EmbeddingFacet::Content));
        let by_summary = nearest(&storage, &scope, &axis(1)).await;
        assert_eq!(by_summary.len(), 1);
        assert_eq!(by_summary[0].id, id);
        assert_eq!(by_summary[0].matched_facet, Some(EmbeddingFacet::Summary));

        // A new node generation retires BOTH facets of the old one.
        let second = summarized_node(&artifact, "unit", c2, "src/unit.rs", "second summary");
        apply_nodes(&storage, scope.clone(), vec![second.clone()]).await;
        assert_eq!(
            facet_windows(&storage, &scope, &id).await,
            vec![
                (content.clone(), c1.value(), Some(c2.value())),
                (summary.clone(), c1.value(), Some(c2.value())),
            ],
            "the prior generation's facets both close at the new generation"
        );
        storage
            .apply_embedding_outcomes(
                &scope,
                vec![
                    facet_write(&second, EmbeddingFacet::Content, axis(2)),
                    facet_write(&second, EmbeddingFacet::Summary, axis(3)),
                ],
            )
            .await
            .expect("embed the second generation");

        // Retiring the content facet leaves the summary facet open and found.
        let mut content_reject = facet_write(&second, EmbeddingFacet::Content, axis(2));
        content_reject.outcome = EmbeddingOutcome::RejectedOverCap;
        storage
            .apply_embedding_outcomes(&scope, vec![content_reject])
            .await
            .expect("retire the content facet alone");
        assert_eq!(
            facet_windows(&storage, &scope, &id).await,
            vec![
                (content.clone(), c1.value(), Some(c2.value())),
                (summary.clone(), c1.value(), Some(c2.value())),
                (summary.clone(), c2.value(), None),
            ],
            "the content window is gone and the summary window untouched"
        );
        assert!(raw_rejected_flag(&storage, &scope, &id).await);
        let after_retire = nearest(&storage, &scope, &axis(2)).await;
        assert_eq!(after_retire.len(), 1);
        assert_eq!(after_retire[0].id, id);
        assert_eq!(
            after_retire[0].matched_facet,
            Some(EmbeddingFacet::Summary),
            "only the summary facet is left to match"
        );

        // Both facets open again, then the node is deleted.
        storage
            .apply_embedding_outcomes(
                &scope,
                vec![facet_write(&second, EmbeddingFacet::Content, axis(2))],
            )
            .await
            .expect("re-embed content");
        storage
            .apply(eviction_changeset(&artifact, "src/unit.rs", c3))
            .await
            .expect("delete the node at c3");
        assert_eq!(
            facet_windows(&storage, &scope, &id).await,
            vec![
                (content.clone(), c1.value(), Some(c2.value())),
                (content, c2.value(), Some(c3.value())),
                (summary.clone(), c1.value(), Some(c2.value())),
                (summary, c2.value(), Some(c3.value())),
            ],
            "deleting the node closes every open facet window at the node close"
        );
        for query in [axis(0), axis(1), axis(2), axis(3)] {
            assert!(
                nearest(&storage, &scope, &query)
                    .await
                    .iter()
                    .all(|hit| hit.id != id),
                "a deleted node's vectors never surface at HEAD"
            );
        }
    }

    /// A node matching on two facets spends ONE result slot, at its nearest
    /// facet, and reports which facet that was.
    #[tokio::test]
    async fn top_k_returns_a_node_once_at_its_nearest_facet() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-facets-once", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let both = summarized_node(&artifact, "both", s1(), "src/both.rs", "a summary");
        let other = eligible_node(&artifact, "other", s1());
        apply_nodes(&storage, scope.clone(), vec![both.clone(), other.clone()]).await;
        let mut near_summary = axis(1);
        near_summary[0] = 0.2;
        storage
            .apply_embedding_outcomes(
                &scope,
                vec![
                    facet_write(&both, EmbeddingFacet::Content, axis(0)),
                    facet_write(&both, EmbeddingFacet::Summary, axis(1)),
                    facet_write(&other, EmbeddingFacet::Content, near_summary),
                ],
            )
            .await
            .expect("seed facets");

        let hits = nearest(&storage, &scope, &axis(1)).await;
        let ids: Vec<&NodeId> = hits.iter().map(|hit| &hit.id).collect();
        assert_eq!(
            ids,
            vec![&both.core.id, &other.core.id],
            "each node once, nearest first, although three vectors are open"
        );
        assert_eq!(hits[0].matched_facet, Some(EmbeddingFacet::Summary));
        assert!(
            (hits[0].score - 1.0).abs() < 1e-6,
            "the reported score is the nearest facet's"
        );
        assert_eq!(hits[1].matched_facet, Some(EmbeddingFacet::Content));

        let one = storage
            .top_k(&axis(1), NonZeroU32::new(1).expect("1"), Some(&scope))
            .await
            .expect("k=1");
        assert_eq!(one.len(), 1);
        let two = storage
            .top_k(&axis(1), NonZeroU32::new(2).expect("2"), Some(&scope))
            .await
            .expect("k=2");
        assert_eq!(
            two.iter().map(|hit| &hit.id).collect::<Vec<_>>(),
            vec![&both.core.id, &other.core.id],
            "a node's second facet never displaces another node from k"
        );
    }

    /// Two artifacts holding the SAME segment under different kinds, each with
    /// a distinct name and veracity, so a join keyed on anything short of the
    /// full `(scope, node_id)` identity would cross the wires.
    async fn seed_projection_pair(storage: &LibsqlStorage) -> (Scope, Scope) {
        let left = ArtifactRef::new("github.com/hylla-io/vector-projection-a", "main").unwrap();
        let right = ArtifactRef::new("github.com/hylla-io/vector-projection-b", "main").unwrap();
        let mut file = eligible_node(&left, "unit", s1());
        file.core.kind = "file.Source".into();
        file.core.name = "unit.rs".into();
        file.core.veracity = Some(0.25);
        let mut func = eligible_node(&right, "unit", s1());
        func.core.kind = "code.Function".into();
        func.core.name = "unit_fn".into();
        func.core.veracity = Some(0.75);
        let (left, right) = (Scope::Artifact(left), Scope::Artifact(right));
        apply_nodes(storage, left.clone(), vec![file.clone()]).await;
        apply_nodes(storage, right.clone(), vec![func.clone()]).await;
        storage
            .apply_embedding_outcomes(
                &left,
                vec![facet_write(&file, EmbeddingFacet::Content, axis(0))],
            )
            .await
            .expect("embed the file node");
        let mut near = axis(0);
        near[1] = 0.5;
        storage
            .apply_embedding_outcomes(
                &right,
                vec![facet_write(&func, EmbeddingFacet::Content, near)],
            )
            .await
            .expect("embed the function node");
        (left, right)
    }

    fn projection(hit: &SearchHit) -> (String, String, Option<f32>) {
        (
            hit.kind.to_string(),
            hit.name.to_string(),
            hit.veracity.map(hylla_model::Veracity::get),
        )
    }

    /// Exact vector hits carry the open node row's kind, name and veracity,
    /// scoped and unscoped.
    #[tokio::test]
    async fn exact_vector_hits_carry_the_node_kind_name_and_veracity() {
        let storage = store().await;
        let (left, right) = seed_projection_pair(&storage).await;
        let k = NonZeroU32::new(8).expect("8");

        let scoped = storage
            .top_k_in(&axis(0), k, Some(&left), VectorSearchMode::Exact)
            .await
            .expect("exact scoped");
        assert_eq!(
            scoped.iter().map(projection).collect::<Vec<_>>(),
            vec![("file.Source".into(), "unit.rs".into(), Some(0.25))]
        );
        let scoped = storage
            .top_k_in(&axis(0), k, Some(&right), VectorSearchMode::Exact)
            .await
            .expect("exact scoped right");
        assert_eq!(
            scoped.iter().map(projection).collect::<Vec<_>>(),
            vec![("code.Function".into(), "unit_fn".into(), Some(0.75))]
        );

        let corpus = storage
            .top_k_in(&axis(0), k, None, VectorSearchMode::Exact)
            .await
            .expect("exact unscoped");
        assert_eq!(
            corpus.iter().map(projection).collect::<Vec<_>>(),
            vec![
                ("file.Source".into(), "unit.rs".into(), Some(0.25)),
                ("code.Function".into(), "unit_fn".into(), Some(0.75)),
            ],
            "each hit is projected from its OWN artifact's node row"
        );
    }

    /// Approximate (ANN) vector hits carry the same projection as exact ones.
    #[tokio::test]
    async fn approximate_vector_hits_carry_the_node_kind_name_and_veracity() {
        let storage = approximate_store(50).await;
        let (left, _right) = seed_projection_pair(&storage).await;
        let k = NonZeroU32::new(8).expect("8");
        let mode = VectorSearchMode::Approximate {
            candidates: NonZeroU32::new(8).expect("8"),
        };

        let scoped = storage
            .top_k_in(&axis(0), k, Some(&left), mode)
            .await
            .expect("approximate scoped");
        assert_eq!(
            scoped.iter().map(projection).collect::<Vec<_>>(),
            vec![("file.Source".into(), "unit.rs".into(), Some(0.25))]
        );
        let corpus = storage
            .top_k_in(&axis(0), k, None, mode)
            .await
            .expect("approximate unscoped");
        assert_eq!(
            corpus.iter().map(projection).collect::<Vec<_>>(),
            vec![
                ("file.Source".into(), "unit.rs".into(), Some(0.25)),
                ("code.Function".into(), "unit_fn".into(), Some(0.75)),
            ]
        );
        assert!(corpus.iter().all(|hit| hit.approximate == Some(true)));
    }

    /// An open vector whose node has no open row is a broken store: both modes
    /// refuse it by name rather than returning a hit with no kind or dropping
    /// it from the result.
    #[tokio::test]
    async fn an_open_vector_without_an_open_node_row_fails_loud_in_both_modes() {
        let storage = approximate_store(50).await;
        storage
            .conn
            .execute(
                "INSERT INTO node_embeddings
                    (scope_kind, artifact_id, branch, node_id, facet, embedding, version_start)
                 VALUES ('artifact', 'github.com/hylla-io/orphan', 'main',
                         'github.com/hylla-io/orphan@main/ghost', 'content',
                         vector('[1,0,0,0,0,0,0,0]'), 1)",
                (),
            )
            .await
            .expect("seed an orphan vector");
        let k = NonZeroU32::new(4).expect("4");
        for mode in [
            VectorSearchMode::Exact,
            VectorSearchMode::Approximate {
                candidates: NonZeroU32::new(4).expect("4"),
            },
        ] {
            let error = storage
                .top_k_in(&axis(0), k, None, mode)
                .await
                .expect_err("an orphan vector must fail loud");
            let cause = std::error::Error::source(&error)
                .and_then(|src| src.downcast_ref::<LibsqlError>())
                .unwrap_or_else(|| panic!("typed libsql cause, got {error:?}"));
            assert!(
                matches!(cause, LibsqlError::CorruptRow(detail)
                    if detail.contains("github.com/hylla-io/orphan@main/ghost")),
                "{mode:?}: {cause:?}"
            );
        }
    }

    /// A summary vector needs an accepted summary on the open row, and an
    /// over-cap summary is refused rather than flagged, both with zero writes.
    #[tokio::test]
    async fn summary_facet_requires_a_summary_and_refuses_an_over_cap_reject() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-facets-gate", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let bare = eligible_node(&artifact, "bare", s1());
        let summarized = summarized_node(&artifact, "summarized", s1(), "src/s.rs", "text");
        apply_nodes(
            &storage,
            scope.clone(),
            vec![bare.clone(), summarized.clone()],
        )
        .await;

        let error = storage
            .apply_embedding_outcomes(
                &scope,
                vec![
                    facet_write(&summarized, EmbeddingFacet::Summary, axis(0)),
                    facet_write(&bare, EmbeddingFacet::Summary, axis(1)),
                ],
            )
            .await
            .expect_err("a summary vector for an unsummarized node must fail loud");
        assert!(
            matches!(&error, LibsqlError::CasDrift { id, cause: CasDriftCause::MalformedIntent, detail }
                if *id == bare.core.id && detail.contains("no accepted summary")),
            "{error:?}"
        );
        assert!(
            facet_windows(&storage, &scope, &summarized.core.id)
                .await
                .is_empty()
        );

        let mut over_cap = facet_write(&summarized, EmbeddingFacet::Summary, axis(0));
        over_cap.outcome = EmbeddingOutcome::RejectedOverCap;
        let error = storage
            .apply_embedding_outcomes(&scope, vec![over_cap])
            .await
            .expect_err("an over-cap summary is refused");
        assert!(
            matches!(&error, LibsqlError::CasDrift { id, cause: CasDriftCause::MalformedIntent, detail }
                if *id == summarized.core.id && detail.contains("over-cap summary")),
            "{error:?}"
        );
        assert!(!raw_rejected_flag(&storage, &scope, &summarized.core.id).await);
    }

    /// Rows written before facets existed are all content: no production
    /// route embedded a summary, so the rebuild tags every legacy row
    /// `content` and keeps its window.
    #[tokio::test]
    async fn pre_facet_table_migrates_every_row_to_the_content_facet() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL,
                     artifact_id TEXT NOT NULL,
                     branch TEXT NOT NULL,
                     node_id TEXT NOT NULL,
                     embedding F32_BLOB(8) NOT NULL,
                     version_start INTEGER NOT NULL,
                     version_end INTEGER,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
                 );
                 INSERT INTO node_embeddings VALUES
                     ('artifact', 'github.com/hylla-io/pre-facet', 'main',
                      'github.com/hylla-io/pre-facet@main/a', vector('[1,0,0,0,0,0,0,0]'), 7, 9),
                     ('artifact', 'github.com/hylla-io/pre-facet', 'main',
                      'github.com/hylla-io/pre-facet@main/a', vector('[0,1,0,0,0,0,0,0]'), 9, NULL);",
            )
            .await
            .expect("seed a pre-facet table");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("ensure migrates");
        storage
            .ensure_schema()
            .await
            .expect("second ensure is a no-op");

        let artifact = ArtifactRef::new("github.com/hylla-io/pre-facet", "main").unwrap();
        let scope = Scope::Artifact(artifact);
        let id = parse_node_id("github.com/hylla-io/pre-facet@main/a").expect("id");
        assert_eq!(
            facet_windows(&storage, &scope, &id).await,
            vec![
                ("content".to_string(), 7, Some(9)),
                ("content".to_string(), 9, None),
            ]
        );
        let error = storage
            .conn
            .execute(
                "INSERT INTO node_embeddings
                    (scope_kind, artifact_id, branch, node_id, embedding, version_start)
                 VALUES ('artifact', 'x', 'main', 'x@main/y', vector('[1,0,0,0,0,0,0,0]'), 1)",
                (),
            )
            .await;
        assert!(
            error.is_err(),
            "a row without a facet is refused, never defaulted"
        );
    }
}
