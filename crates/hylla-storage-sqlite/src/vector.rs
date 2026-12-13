//! Embedding storage — the [`hylla_storage::VectorIndex`] capability the
//! embedded SQLite adapter advertises via `Storage::vector()`.
//!
//! An embedding is stored as its components' little-endian `f32` bytes, in
//! order, with no header: `4 * dim` bytes per row, enforced by a CHECK on the
//! column. Windows, facets and the reject flag are ordinary SQL.
//!
//! Search is EXACT: every open vector in scope is scored by
//! [`crate::distance`]'s cosine distance and the nearest `k` are returned, so
//! a result is never short of what the corpus holds. There is no approximate
//! index; asking for one is refused with
//! [`SqliteError::ApproximateSearchUnavailable`] before anything is read.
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
    EmbeddingFacet, Locator, NodeCore, NodeId, Scope, SearchHit, Snapshot, VectorSearchMode,
};
use hylla_sqlite::upgrade::Probe;
use hylla_storage::{
    CasDriftCause, EmbeddingApplyReport, EmbeddingOutcome, EmbeddingWrite, OpenVector,
    StorageError, VectorIndex,
};
use rusqlite::types::Value;
use rusqlite::{Connection, Row, Rows, TransactionBehavior};

use crate::apply::LayoutScope;
use crate::distance::COS_DISTANCE_FN;
use crate::search::parse_node_id;
use crate::window::{Layout, PerLayout, per_layout};
use crate::{
    SqliteError, SqliteStorage,
    artifact_mutation::{bump_mutation_epoch, reject_applied_checkpoint},
    conn::returned_rows,
    scope_columns,
};

/// Renders the `node_embeddings` table DDL for a CONFIGURED width `dim`.
///
/// The table holds exactly one width, fixed at creation — that width is a
/// PARAMETER supplied via [`SqliteStorage::configure_embedding_dim`]
/// (the dim-as-parameter ruling), never a hardcoded constant. `dim` is a
/// `NonZeroU32` (`> 0` by type) rendered directly into the DDL, so no
/// SQL-injection surface exists (an integer literal, not caller text).
///
/// WG6 snapshot window: `snapshot_start` (NOT NULL, in the PK) + nullable
/// `snapshot_end` mirror the `nodes`-table half-open window semantics
/// (`crate::schema`, `snapshot_end IS NULL` = open at HEAD). `snapshot_start` is
/// in the PK so re-embedding at a LATER snapshot can CLOSE the prior row and
/// OPEN a new one WITHOUT clobbering history (a second embedding for the same
/// identity leaves BOTH rows physically present) — exactly the `nodes`
/// composite-PK time-travel idiom. `top_k` then filters `snapshot_end IS NULL`
/// so a stale-window vector never surfaces at HEAD. Embeddings stamp snapshot
/// windows (ingest-count bands), under the same column names as `nodes` and
/// `edges`.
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

/// The `embedding` column: a BLOB of exactly `4 * dim` bytes.
///
/// The CHECK is what makes the width a property of the table rather than of
/// whichever handle wrote the row: SQLite gives a BLOB column no length, so
/// without it a writer configured at another width, or one that bypasses this
/// adapter, could store a vector no query can be compared with. `typeof` is
/// checked too because `length` counts characters of a TEXT value, which a
/// BLOB-affinity column stores unconverted.
///
/// [`parse_embedding_dim`] reads the width back from this text, so the two
/// change together.
fn embedding_column_sql(dim: NonZeroU32) -> String {
    format!(
        "embedding BLOB NOT NULL \
         CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * {dim})"
    )
}

/// `(column_name, pk_position)` for every column of `node_embeddings`, empty
/// when the table is absent. Read to the end and released before returning, so
/// the caller may rebuild the table next.
fn embedding_table_columns(conn: &Connection) -> Result<Vec<(String, i64)>, SqliteError> {
    let mut stmt = conn.prepare("SELECT name, pk FROM pragma_table_info('node_embeddings')")?;
    let mut rows = stmt.query(())?;
    let mut columns = Vec::new();
    while let Some(row) = rows.next()? {
        columns.push((row.get(0)?, row.get(1)?));
    }
    Ok(columns)
}

/// Column list + key of the faceted table, shared by the fresh create and the
/// facet and uuid migrations so the shapes cannot drift.
///
/// `uuid` names one version row, as on `nodes`: a new window is a new
/// row and so a new uuid, while an in-place re-embed of the same window keeps
/// its own.
fn faceted_columns_sql(dim: NonZeroU32) -> String {
    format!(
        "    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    facet TEXT NOT NULL CHECK (facet IN ('{content}', '{summary}')),
    {embedding},
    snapshot_start INTEGER NOT NULL,
    snapshot_end INTEGER,
    uuid TEXT NOT NULL UNIQUE {uuid},
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, facet, snapshot_start)",
        content = EmbeddingFacet::Content.as_str(),
        summary = EmbeddingFacet::Summary.as_str(),
        embedding = embedding_column_sql(dim),
        uuid = hylla_sqlite::uuid_v4_default!(),
    )
}

/// The rebuild scratch name for giving `node_embeddings` its uuid column.
const EMBEDDING_UUID_REBUILD_TABLE: &str = "node_embeddings_uuid_rebuild";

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

/// Reads the width the `embedding` COLUMN enforces from a `node_embeddings`
/// `CREATE TABLE` DDL, for the open-time width-consistency check.
///
/// The width lives in the column's own CHECK ([`embedding_column_sql`]), so
/// the schema is the one record of it and a table cannot disagree with a
/// width stored somewhere else.
///
/// COLUMN-scoped: a drifted table carrying an AUXILIARY vector column with its
/// own width CHECK before `embedding` must report the `embedding` width, never
/// the auxiliary one, which would let a store configured at the auxiliary
/// width pass over vectors of another. The match therefore starts at the
/// `embedding` column NAME, at an identifier boundary — so neither the table
/// name `node_embeddings` nor a column such as `aux_embedding` is mistaken for
/// it — and must continue with exactly this adapter's type and CHECK.
///
/// Returns `None` for anything else: no such column, a column with no width
/// CHECK, a CHECK of another shape. The caller distinguishes ABSENT (no
/// `sqlite_master` row) from PRESENT-but-`None`: the latter is a drifted or
/// foreign table and fails LOUD via [`SqliteError::VectorSchemaUnparseable`],
/// NEVER treated as absent.
///
/// SQL keywords and identifiers are case-insensitive and whitespace between
/// tokens is free, so the comparison runs on an ASCII-uppercased copy with
/// whitespace removed.
fn parse_embedding_dim(create_sql: &str) -> Option<usize> {
    const COLUMN: &str =
        "EMBEDDINGBLOBNOTNULLCHECK(TYPEOF(EMBEDDING)='BLOB'ANDLENGTH(EMBEDDING)=4*";
    let squeezed: String = create_sql
        .chars()
        .filter(|c| !c.is_ascii_whitespace())
        .map(|c| c.to_ascii_uppercase())
        .collect();
    let is_ident = |b: u8| b.is_ascii_alphanumeric() || b == b'_';

    let mut from = 0;
    while let Some(rel) = squeezed[from..].find(COLUMN) {
        let start = from + rel;
        // Always advance past this occurrence so a boundary miss cannot loop.
        from = start + 1;
        if start > 0 && is_ident(squeezed.as_bytes()[start - 1]) {
            continue;
        }
        let rest = &squeezed[start + COLUMN.len()..];
        let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
        if rest[digits.len()..].starts_with(')') {
            return digits.parse::<usize>().ok();
        }
    }
    None
}

/// The WG6 version-window shape of an on-disk `node_embeddings` table, as
/// classified from its `pragma_table_info` columns.
///
/// The migration completeness probe MUST distinguish the FULL WG6 shape from a
/// merely-`snapshot_start`-present one: accepting a partial table (the old probe)
/// let `top_k` / the superseding upsert reference a missing `snapshot_end` at
/// RUNTIME. Every non-fresh, non-fully-versioned table is either migratable
/// (clean pre-WG6) or a fail-loud drift.
#[derive(Debug, PartialEq, Eq)]
enum Wg6Shape {
    /// No `node_embeddings` table (empty `pragma_table_info`).
    Absent,
    /// Clean pre-WG6: neither `snapshot_start` nor `snapshot_end` present — a
    /// well-formed identity-only-PK table the migration rebuilds.
    PreWg6,
    /// Full WG6 shape: `snapshot_start` present AND IN the PK, `snapshot_end`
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
/// Full WG6 requires `snapshot_start` present AND in the PK (so a re-embed opens
/// a SECOND row for one identity without a clobber — the composite-PK time-travel
/// idiom) AND a nullable `snapshot_end`. Any strict subset = `Partial`, naming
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
            "snapshot_start" => {
                has_start = true;
                start_in_pk = *pk > 0;
            }
            "snapshot_end" => has_end = true,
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
        missing.push("snapshot_start column");
    } else if !start_in_pk {
        missing.push("snapshot_start in PRIMARY KEY");
    }
    if !has_end {
        missing.push("snapshot_end column");
    }
    Wg6Shape::Partial {
        missing: missing.join(", "),
    }
}

impl SqliteStorage {
    /// Idempotently creates the vector table AT THE CONFIGURED WIDTH. Safe to
    /// call on an already-initialized database.
    ///
    /// Capability-ACTIVATION: does NOTHING when no width is configured — an
    /// unconfigured store is honestly vector-LESS (no `node_embeddings` table,
    /// [`hylla_storage::Storage::vector`] probes `None`), never a silent
    /// default-width table. Called unconditionally by
    /// [`crate::SqliteStorage::ensure_schema`], so the no-op keeps the whole
    /// `ensure_schema` path green on a vector-less store.
    ///
    /// When a width IS configured, OPENING AN EXISTING `node_embeddings` table
    /// whose `embedding` column enforces a different width fails LOUD with
    /// [`SqliteError::VectorDimMismatch`] (never a silent
    /// re-create or a mixed-width table), detected by reading the on-disk
    /// table DDL from `sqlite_master`.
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
    /// - [`SqliteError::VectorDimMismatch`] if an existing (or race-won) table's
    ///   width ≠ the configured width.
    /// - [`SqliteError::VectorSchemaUnparseable`] if a pre-existing table is
    ///   present but its `embedding` width is unparseable.
    /// - [`SqliteError::Backend`] if an underlying query/`execute_batch` fails.
    /// - [`SqliteError::NotBuiltForLean`] on a Lean board file, and
    ///   [`SqliteError::SchemaTooNew`] or [`SqliteError::SchemaTooOld`] for a
    ///   file this build cannot read, each before anything is written.
    pub async fn ensure_vector_schema(&self) -> Result<(), SqliteError> {
        let this = self.clone();
        self.conn
            .with_conn(move |conn| {
                // The set-up and the sweep are shaped for Legacy and Compact
                // tables, so a Lean file, or a stamp this build does not
                // know, is refused before either runs.
                let format = crate::schema::read_open_format(conn, this.role)?;
                crate::schema::refuse_lean(format, "the vector index")?;
                let layout = crate::schema::layout_of(format);
                this.vector_schema_door(conn, layout, &crate::schema::UpgradeGuard)?;
                // Data repair, not the format: it runs after the door, outside
                // the leave, as at the end of `ensure_schema`.
                this.record_embedding_sweep_warning(embedding_sweep_at_open(conn, layout)?);
                Ok(())
            })
            .await
    }

    /// The width of the vector index the FILE holds, `None` when it holds
    /// none, read without writing and without waiting behind this store's
    /// writes, whatever width this handle is configured at. A caller that
    /// must not wait on a held write lock asks this before making an index.
    ///
    /// # Errors
    /// [`SqliteError::VectorSchemaUnparseable`] for a table whose width
    /// cannot be read; driver failures.
    pub async fn stored_vector_width(&self) -> Result<Option<usize>, SqliteError> {
        self.conn
            .with_read(|conn| Self::existing_embedding_dim(conn))
            .await
    }

    /// Whether [`Self::ensure_vector_schema_ungated`] would write nothing on
    /// this file: the looks it makes before each write, in its order. A width
    /// it refuses is refused here the same way, so an open that skips the
    /// steps still fails where the steps would.
    ///
    /// # Errors
    /// [`SqliteError::VectorDimMismatch`] for a table of another width than
    /// the configured one; [`SqliteError::VectorSchemaUnparseable`] for a
    /// width that cannot be read; [`SqliteError::Backend`] if a read fails.
    pub(crate) fn vector_schema_current(
        &self,
        conn: &Connection,
        layout: Layout,
    ) -> Result<bool, SqliteError> {
        match (self.embedding_dim(), Self::existing_embedding_dim(conn)?) {
            (Some(dim), Some(existing)) if existing != dim.get() as usize => {
                return Err(SqliteError::VectorDimMismatch {
                    existing,
                    configured: dim.get() as usize,
                });
            }
            (Some(_), Some(_)) => {}
            // The create batch makes the table.
            (Some(_), None) => return Ok(false),
            (None, Some(existing)) => {
                u32::try_from(existing)
                    .ok()
                    .and_then(NonZeroU32::new)
                    .ok_or_else(|| SqliteError::VectorSchemaUnparseable {
                        ddl: format!("node_embeddings embedding width {existing}"),
                    })?;
            }
            (None, None) => return Ok(true),
        }
        let columns = embedding_table_columns(conn)?;
        if classify_wg6(&columns) != Wg6Shape::Versioned
            || classify_facet(&columns) != FacetShape::Keyed
            || !columns.iter().any(|(name, _)| name == "uuid")
        {
            return Ok(false);
        }
        Ok(crate::schema::objects_current(
            conn,
            &crate::schema::snapshot_trigger_sql(layout, "node_embeddings"),
        )? && crate::board_embed_guard::guard_in_place(conn, layout)?)
    }

    /// The vector door: the vector index is set up only inside `guard`'s
    /// leave, and a file that needs nothing of it is left as it was.
    ///
    /// # Errors
    /// As [`Self::ensure_vector_schema_ungated`], or the guard's refusal.
    pub(crate) fn vector_schema_door(
        &self,
        conn: &mut Connection,
        layout: Layout,
        guard: &dyn crate::schema::AskLeave,
    ) -> Result<(), SqliteError> {
        crate::schema::door(
            conn,
            guard,
            &|conn| self.vector_schema_probe(conn, layout),
            &mut |conn, _leave| self.ensure_vector_schema_ungated(conn, layout),
        )
    }

    /// Whether the vector door owes the file a step: the vector index. It only
    /// reads, inside one deferred transaction, so it takes no write lock.
    ///
    /// # Errors
    /// As [`Self::vector_schema_current`].
    pub(crate) fn vector_schema_probe(
        &self,
        conn: &Connection,
        layout: Layout,
    ) -> Result<Probe<&'static str>, SqliteError> {
        crate::schema::probe_in_one_read(conn, |read| {
            Ok((!self.vector_schema_current(read, layout)?).then_some("vector index"))
        })
    }

    /// Vector-schema body for an operation that already holds the connection.
    pub(crate) fn ensure_vector_schema_ungated(
        &self,
        conn: &mut Connection,
        layout: Layout,
    ) -> Result<(), SqliteError> {
        // PRE-CHECK: reject a pre-existing wrong-width (or unparseable) table
        // BEFORE a rebuild below could copy its rows into a table of the
        // configured width.
        let existing = Self::existing_embedding_dim(conn)?;
        let dim = match (self.embedding_dim(), existing) {
            (Some(dim), Some(existing)) if existing != dim.get() as usize => {
                return Err(SqliteError::VectorDimMismatch {
                    existing,
                    configured: dim.get() as usize,
                });
            }
            (Some(dim), _) => dim,
            // An unconfigured handle still brings a table it finds to the
            // current shape, at the table's own width: the table's own CHECK
            // is the one record of its width.
            (None, Some(existing)) => u32::try_from(existing)
                .ok()
                .and_then(NonZeroU32::new)
                .ok_or_else(|| SqliteError::VectorSchemaUnparseable {
                    ddl: format!("node_embeddings embedding width {existing}"),
                })?,
            // Vector-less: no width configured and no table, so create nothing
            // (honest capability-less, not a guessed default width).
            (None, None) => return Ok(()),
        };

        // WG6 MIGRATION: a table shaped BEFORE the version-window columns existed
        // is rebuilt to the versioned schema. Runs AFTER the width pre-check (so a
        // wrong-width table never gets migrated) and BEFORE the create batch (so
        // the `CREATE TABLE IF NOT EXISTS` no-ops over the already-versioned table
        // a migration produced). No-op on a fresh store (table absent — the create
        // batch builds the versioned shape directly) or an already-versioned one.
        Self::migrate_embeddings_version_columns(conn, dim)?;
        Self::migrate_embeddings_facet_column(conn, dim)?;
        Self::migrate_embeddings_uuid_column(conn, dim)?;

        if let Some(configured) = self.embedding_dim() {
            conn.execute_batch(&vector_schema_sql(configured))?;

            // RE-CHECK (race close): if a concurrently-opened handle created the
            // table at ITS width between our absent pre-check and here, our
            // `CREATE TABLE IF NOT EXISTS` silently no-opped — verify the width we
            // actually ended up sharing and fail loud on drift.
            Self::verify_on_disk_width(conn, configured.get() as usize)?;
        }

        // After every rebuild above, which drops the table's triggers with it.
        conn.execute_batch(&crate::schema::snapshot_trigger_sql(
            layout,
            "node_embeddings",
        ))?;
        crate::board_embed_guard::ensure_guard_at_open(conn, layout)?;
        Ok(())
    }

    /// Rebuilds a faceted table that predates per-row uuids, so every
    /// existing version row gets one exactly once.
    ///
    /// Probe and rebuild share one `IMMEDIATE` transaction, as the facet
    /// migration's do, so a racing handle re-probes the finished table and
    /// no-ops, and a crash leaves the old table whole for the next open.
    ///
    /// # Errors
    /// [`SqliteError::VectorSchemaPartialWg6`] /
    /// [`SqliteError::VectorSchemaFacetOutsideKey`] if the table is not in the
    /// faceted shape when this runs; otherwise as
    /// [`crate::schema::rebuild_table`], with the whole transaction rolled back.
    fn migrate_embeddings_uuid_column(
        conn: &mut Connection,
        dim: NonZeroU32,
    ) -> Result<(), SqliteError> {
        if !node_embeddings_table_present(conn)? {
            return Ok(());
        }
        // A table that has the column takes no lock.
        if embedding_table_columns(conn)?
            .iter()
            .any(|(name, _)| name == "uuid")
        {
            return Ok(());
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let columns = embedding_table_columns(&tx)?;
        if columns.iter().any(|(name, _)| name == "uuid") {
            tx.rollback()?;
            return Ok(());
        }
        match (classify_wg6(&columns), classify_facet(&columns)) {
            (Wg6Shape::Absent, _) => {
                tx.rollback()?;
                return Ok(());
            }
            (Wg6Shape::Versioned, FacetShape::Keyed) => {}
            (_, FacetShape::OutsideKey) => {
                tx.rollback()?;
                return Err(SqliteError::VectorSchemaFacetOutsideKey);
            }
            (Wg6Shape::Partial { missing }, _) => {
                tx.rollback()?;
                return Err(SqliteError::VectorSchemaPartialWg6 { missing });
            }
            (Wg6Shape::PreWg6, _) => {
                tx.rollback()?;
                return Err(SqliteError::VectorSchemaPartialWg6 {
                    missing: "snapshot_start column, snapshot_end column".to_string(),
                });
            }
            (Wg6Shape::Versioned, FacetShape::Missing) => {
                tx.rollback()?;
                return Err(SqliteError::VectorSchemaPartialWg6 {
                    missing: "facet in PRIMARY KEY".to_string(),
                });
            }
        }
        crate::schema::rebuild_table(
            &tx,
            "node_embeddings",
            EMBEDDING_UUID_REBUILD_TABLE,
            &format!("(\n{}\n)", faceted_columns_sql(dim)),
            &[],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Re-reads the ACTUAL on-disk `embedding` width and fails loud if it
    /// differs from `configured`. The race-closing half of
    /// [`Self::ensure_vector_schema`], factored out so the
    /// both-handles-saw-absent create interleave is directly testable.
    ///
    /// # Errors
    /// - [`SqliteError::VectorDimMismatch`] if the on-disk width ≠ `configured`
    ///   (a create-race loser sharing another handle's table).
    /// - [`SqliteError::VectorSchemaMissing`] if the table is absent right after
    ///   a `CREATE TABLE IF NOT EXISTS` — an invariant violation (the create
    ///   would have errored), surfaced typed rather than as a silent `Ok`.
    /// - [`SqliteError::VectorSchemaUnparseable`] / [`SqliteError::Backend`] as
    ///   propagated by the on-disk width read.
    fn verify_on_disk_width(conn: &Connection, configured: usize) -> Result<(), SqliteError> {
        match Self::existing_embedding_dim(conn)? {
            Some(actual) if actual == configured => Ok(()),
            Some(actual) => Err(SqliteError::VectorDimMismatch {
                existing: actual,
                configured,
            }),
            None => Err(SqliteError::VectorSchemaMissing),
        }
    }

    /// Reads the width an EXISTING `node_embeddings` table's `embedding`
    /// column enforces, from `sqlite_master`. Backs
    /// [`Self::ensure_vector_schema`]'s open-time width-consistency check.
    ///
    /// `Ok(None)` means the table is genuinely ABSENT (no `sqlite_master` row).
    /// A PRESENT table whose `embedding` width is unparseable is NOT collapsed
    /// into `None` — it fails LOUD with
    /// [`SqliteError::VectorSchemaUnparseable`], so a drifted/foreign table
    /// (aux-column-first, mangled type) can never be silently reused under the
    /// configured width (the S3 bypass). Only true absence lets the caller
    /// proceed to create.
    ///
    /// # Errors
    /// - [`SqliteError::VectorSchemaUnparseable`] if the table exists but its
    ///   `embedding` column width cannot be parsed.
    /// - [`SqliteError::Backend`] if the `sqlite_master` query fails.
    fn existing_embedding_dim(conn: &Connection) -> Result<Option<usize>, SqliteError> {
        let mut stmt = conn.prepare(
            "SELECT sql FROM sqlite_master WHERE type='table' AND name='node_embeddings'",
        )?;
        let mut rows = stmt.query(())?;
        match rows.next()? {
            Some(row) => {
                let sql: String = row.get(0)?;
                match parse_embedding_dim(&sql) {
                    Some(width) => Ok(Some(width)),
                    None => Err(SqliteError::VectorSchemaUnparseable { ddl: sql }),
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
    /// existing PRIMARY KEY, and WG6 needs `snapshot_start` IN the PK (so a
    /// re-embed can open a second row for one identity without a clobber). The
    /// only path is the classic create-new / copy / drop / rename dance, wrapped
    /// in ONE `execute_transactional_batch` — a REAL `BEGIN`/`COMMIT` txn — so it
    /// is all-or-nothing: a crash (or mid-batch failure) between the `DROP` and
    /// the `RENAME` rolls back to the pre-WG6 table, never leaving an empty
    /// migrated table (silent embedding loss) or a stranded `_wg6` scratch table
    /// (retries failing `table exists`). NOTE: plain `execute_batch` autocommits
    /// per statement (no atomicity) — never sufficient here.
    ///
    /// BACKFILL SNAPSHOT = `committed(1)` (band 1, open at HEAD): a truthful
    /// committed band for embeddings that predate snapshot stamping, chosen so
    /// EVERY pre-existing embedding stays `snapshot_end IS NULL` and thus visible
    /// to `top_k` — zero loss, never a silent drop.
    ///
    /// IDEMPOTENT: a no-op when the table is absent (fresh store) or already
    /// carries `snapshot_start` (already migrated). FAIL-LOUD on an impossible
    /// backfill (drifted duplicate identities, see
    /// [`SqliteError::VectorMigrationBackfillConflict`]).
    ///
    /// # Errors
    /// - [`SqliteError::VectorMigrationBackfillConflict`] if duplicate identities
    ///   would collide on the backfill snapshot (foreign/drifted table).
    /// - [`SqliteError::Backend`] if the `committed(1)` derivation overflows
    ///   (unreachable — band 1) or the underlying query /
    ///   `execute_transactional_batch` fails (whole txn rolled back).
    fn migrate_embeddings_version_columns(
        conn: &mut Connection,
        dim: NonZeroU32,
    ) -> Result<(), SqliteError> {
        // Cheap fast-path: a truly-absent table needs no write lock at all. This
        // is only a HINT — the authoritative shape re-probe runs INSIDE the write
        // txn below, closing the two-handle race (a handle that observes "absent"
        // or "pre-WG6" here, yields, and another handle migrates + writes a v2
        // embedding, must NOT then rebuild the now-versioned table and regress it).
        if !node_embeddings_table_present(conn)? {
            return Ok(());
        }
        // A versioned table takes no lock. Any other shape is decided by the
        // re-probe under the lock below.
        if classify_wg6(&embedding_table_columns(conn)?) == Wg6Shape::Versioned {
            return Ok(());
        }

        // IMMEDIATE txn: acquires the write lock at BEGIN, so a second handle
        // racing this same migration BLOCKS here until we commit, then re-probes
        // the now-versioned table and no-ops. Probe + rebuild are therefore atomic
        // w.r.t. other handles — INVARIANT: a migration never destroys or regresses
        // a row written by an already-completed WG6 migration.
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;

        // Re-probe the FULL WG6 shape INSIDE the txn (V1 completeness + V2 race
        // close). `pragma_table_info` yields one row per column; `pk > 0` = the
        // column's position in the PRIMARY KEY.
        let columns = embedding_table_columns(&tx)?;
        match classify_wg6(&columns) {
            // Raced away to absent, or another handle already migrated: nothing to
            // do. Rollback releases the write lock (we wrote nothing).
            Wg6Shape::Absent | Wg6Shape::Versioned => {
                tx.rollback()?;
                return Ok(());
            }
            // Partial/drifted shape: fail LOUD rather than accept-then-fail at
            // runtime (V1). Rollback first — zero writes.
            Wg6Shape::Partial { missing } => {
                tx.rollback()?;
                return Err(SqliteError::VectorSchemaPartialWg6 { missing });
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
            let mut stmt = tx.prepare(
                "SELECT COUNT(node_id) FROM (
                         SELECT node_id FROM node_embeddings
                         GROUP BY scope_kind, artifact_id, branch, node_id
                         HAVING COUNT(node_id) > 1
                     )",
            )?;
            let mut rows = stmt.query(())?;
            match rows.next()? {
                Some(row) => row.get(0)?,
                None => 0,
            }
        };
        if duplicates > 0 {
            tx.rollback()?;
            return Err(SqliteError::VectorMigrationBackfillConflict {
                duplicates: usize::try_from(duplicates).unwrap_or(usize::MAX),
            });
        }

        // `committed(1)` = `1 * SCALE`, provably overflow-free (band 1) — the
        // `expect` asserts that invariant, never a reachable runtime failure.
        let backfill = Snapshot::committed(1)
            .expect("committed band 1 never overflows i64")
            .value();
        // Rebuild statement-by-statement on the SAME txn (all-or-nothing at
        // `commit`). `dim`/`backfill` render as integer literals (both non-caller
        // values), so no injection surface.
        tx.execute(
            &format!(
                r#"CREATE TABLE node_embeddings_wg6 (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    {embedding},
    snapshot_start INTEGER NOT NULL,
    snapshot_end INTEGER,
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
)"#,
                embedding = embedding_column_sql(dim),
            ),
            (),
        )?;
        tx.execute(
            &format!(
                "INSERT INTO node_embeddings_wg6
                    (scope_kind, artifact_id, branch, node_id, embedding, snapshot_start, snapshot_end)
                 SELECT scope_kind, artifact_id, branch, node_id, embedding, {backfill}, NULL
                 FROM node_embeddings"
            ),
            (),
        )
        ?;
        tx.execute("DROP TABLE node_embeddings", ())?;
        tx.execute(
            "ALTER TABLE node_embeddings_wg6 RENAME TO node_embeddings",
            (),
        )?;
        // Commit atomically: a crash before this point rolls back to the pre-WG6
        // table (zero embedding loss, no stranded `_wg6` scratch table).
        tx.commit()?;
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
    /// [`SqliteError::VectorSchemaFacetOutsideKey`] for a `facet` column outside
    /// the key; [`SqliteError::VectorSchemaPartialWg6`] if the table is not
    /// fully versioned when this runs; [`SqliteError::Backend`] otherwise, with
    /// the whole transaction rolled back.
    fn migrate_embeddings_facet_column(
        conn: &mut Connection,
        dim: NonZeroU32,
    ) -> Result<(), SqliteError> {
        if !node_embeddings_table_present(conn)? {
            return Ok(());
        }
        // A faceted table takes no lock.
        if classify_facet(&embedding_table_columns(conn)?) == FacetShape::Keyed {
            return Ok(());
        }
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let columns = embedding_table_columns(&tx)?;
        match (classify_wg6(&columns), classify_facet(&columns)) {
            (Wg6Shape::Absent, _) | (_, FacetShape::Keyed) => {
                tx.rollback()?;
                return Ok(());
            }
            (_, FacetShape::OutsideKey) => {
                tx.rollback()?;
                return Err(SqliteError::VectorSchemaFacetOutsideKey);
            }
            (Wg6Shape::Versioned, FacetShape::Missing) => {}
            (Wg6Shape::PreWg6, FacetShape::Missing) => {
                tx.rollback()?;
                return Err(SqliteError::VectorSchemaPartialWg6 {
                    missing: "snapshot_start column, snapshot_end column".to_string(),
                });
            }
            (Wg6Shape::Partial { missing }, FacetShape::Missing) => {
                tx.rollback()?;
                return Err(SqliteError::VectorSchemaPartialWg6 { missing });
            }
        }

        tx.execute(
            &format!(
                "CREATE TABLE node_embeddings_faceted (\n{}\n)",
                faceted_columns_sql(dim)
            ),
            (),
        )?;
        tx.execute(
            "INSERT INTO node_embeddings_faceted
                (scope_kind, artifact_id, branch, node_id, facet, embedding,
                 snapshot_start, snapshot_end)
             SELECT scope_kind, artifact_id, branch, node_id, ?1, embedding,
                    snapshot_start, snapshot_end
             FROM node_embeddings",
            [EmbeddingFacet::Content.as_str()],
        )?;
        tx.execute("DROP TABLE node_embeddings", ())?;
        tx.execute(
            "ALTER TABLE node_embeddings_faceted RENAME TO node_embeddings",
            (),
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Classifies the on-disk `node_embeddings` table's [`Wg6Shape`] from
    /// `pragma_table_info`. Backs the migration's completeness decision and the
    /// race/partial-shape tests.
    ///
    /// # Errors
    /// [`SqliteError::Backend`] if the `pragma_table_info` query fails.
    #[cfg(test)]
    async fn embeddings_wg6_shape(&self) -> Result<Wg6Shape, SqliteError> {
        self.conn
            .with_conn(|conn| Ok(classify_wg6(&embedding_table_columns(conn)?)))
            .await
    }

    /// The CONFIGURED width, or a loud [`SqliteError::VectorNotConfigured`].
    /// The inherent vector write/query methods call this instead of assuming a
    /// default width (dim = required parameter).
    fn require_dim(&self) -> Result<usize, SqliteError> {
        self.embedding_dim()
            .map(|d| d.get() as usize)
            .ok_or(SqliteError::VectorNotConfigured)
    }

    /// The CONFIGURED width, guarding BOTH failure modes an inherent vector op
    /// can hit before it ever touches `node_embeddings`: an UNSET width
    /// ([`SqliteError::VectorNotConfigured`]) AND the configure-after-ensure
    /// footgun where the width is set but the DDL never ran
    /// ([`SqliteError::VectorSchemaMissing`]). Every vector query/write funnels
    /// through here so the footgun surfaces as a typed, actionable error instead
    /// of the engine's opaque "no such table" wrapped in `Backend`. The table's
    /// presence is read from `sqlite_master`, never inferred from that message.
    ///
    /// # Errors
    /// - [`SqliteError::VectorNotConfigured`] if no width is configured.
    /// - [`SqliteError::VectorSchemaMissing`] if the width is configured but the
    ///   `node_embeddings` table was never created (configure-after-ensure).
    /// - [`SqliteError::Backend`] if the `sqlite_master` probe fails.
    fn require_vector_ready(&self, conn: &Connection) -> Result<usize, SqliteError> {
        let dim = self.require_dim()?;
        if !node_embeddings_table_present(conn)? {
            return Err(SqliteError::VectorSchemaMissing);
        }
        Ok(dim)
    }
}

/// The open vector rows of one node, every facet, as
/// [`close_retired_embedding_windows`] reads them.
pub(crate) const OPEN_FACETS_OF_NODE_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT facet, snapshot_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                       AND node_id = ?4 AND ",
    w::open!()
));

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
pub(crate) fn close_retired_embedding_windows(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    retired: &[crate::apply::RetiredNodeEmbeddingWindow],
) -> Result<(), SqliteError> {
    if retired.is_empty() {
        return Ok(());
    }

    if !node_embeddings_table_present(tx)? {
        return Ok(());
    }

    for retirement in retired {
        if !is_embedding_committed_snapshot(retirement.close_at) {
            return Err(SqliteError::CasDrift {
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
            let mut stmt = tx.prepare(OPEN_FACETS_OF_NODE_SQL.get(layout))?;
            let mut rows =
                stmt.query((scope_kind, artifact_id, branch, retirement.node_id.as_str()))?;
            while let Some(row) = rows.next()? {
                let facet = parse_facet(&row.get::<_, String>(0)?)?;
                if open.insert(facet, row.get::<_, i64>(1)?).is_some() {
                    return Err(SqliteError::CasDrift {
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
                return Err(SqliteError::CasDrift {
                    id: retirement.node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: format!(
                        "structurally retired node has future open embedding row at {open_start}, after close snapshot {close_at}"
                    ),
                });
            }

            let changed = if open_start == close_at {
                returned_rows(
                    tx,
                    crate::embedding_rows::DELETE_RETIRED_AT_START_SQL.get(layout),
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        retirement.node_id.as_str(),
                        facet.as_str(),
                        open_start,
                    ),
                )?
            } else {
                returned_rows(
                    tx,
                    crate::embedding_rows::CLOSE_RETIRED_SQL.get(layout),
                    (
                        scope_kind,
                        artifact_id,
                        branch,
                        retirement.node_id.as_str(),
                        facet.as_str(),
                        open_start,
                        close_at,
                    ),
                )?
            };
            if changed != 1 {
                return Err(SqliteError::CasDrift {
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
fn parse_facet(raw: &str) -> Result<EmbeddingFacet, SqliteError> {
    EmbeddingFacet::parse(raw)
        .ok_or_else(|| SqliteError::CorruptRow(format!("unknown embedding facet {raw:?}")))
}

/// Whether the physical vector table exists, probed through `tx` rather than
/// through a handle's configured capability: an unconfigured handle must still
/// maintain history another configured handle created, and an absent table is a
/// valid vector-less store rather than a backend error.
fn node_embeddings_table_present(tx: &Connection) -> Result<bool, SqliteError> {
    let mut stmt = tx.prepare(
        "SELECT 1 FROM sqlite_master
             WHERE type = 'table' AND name = 'node_embeddings'",
    )?;
    let mut rows = stmt.query(())?;
    let present = rows.next()?.is_some();
    Ok(present)
}

/// "The joined node row is open", in [`SqliteStorage::exact_top_k_on`]'s
/// join on `nodes m`.
pub(crate) const EXACT_TOP_K_M_OPEN: PerLayout = per_layout!(|w| w::open!("m."));

/// The HEAD clause a vector search opens its filter with: the embedding row
/// is open.
pub(crate) const VECTOR_HEAD_SQL: PerLayout = per_layout!(|w| w::open!("n."));

/// The start of one facet's open vector row; test writers only.
#[cfg(test)]
pub(crate) const OPEN_FACET_START_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND ",
    w::open!()
));

/// Closes one facet's open vector row at `?6`; test writers only.
#[cfg(test)]
pub(crate) const CLOSE_OPEN_FACET_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE node_embeddings SET snapshot_end = ?6
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND ",
    w::open!()
));

/// Rewrites one facet's open vector in place to `?6`; test writers only.
#[cfg(test)]
pub(crate) const REWRITE_OPEN_FACET_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE node_embeddings SET embedding = ?6
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND ",
    w::open!()
));

/// "This identity has a vector row whose window holds `?5`", any facet. The
/// four leading columns are the primary key's prefix, so each probe is one
/// index seek.
pub(crate) const VECTOR_OPEN_AT_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT 1 FROM node_embeddings
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
       AND snapshot_start <= ?5 AND (",
    w::open!(),
    " OR snapshot_end > ?5)
     LIMIT 1"
));

/// The ids of `ids` holding a vector in `scope` at `at`; none when the store
/// has no vector table.
fn vectors_open_at_on(
    conn: &Connection,
    layout: Layout,
    scope: &Scope,
    ids: &[NodeId],
    at: Snapshot,
) -> Result<Vec<NodeId>, SqliteError> {
    if !node_embeddings_table_present(conn)? {
        return Ok(Vec::new());
    }
    let (scope_kind, artifact_id, branch) = scope_columns(scope);
    let mut stmt = conn.prepare(VECTOR_OPEN_AT_SQL.get(layout))?;
    let mut open = Vec::new();
    for id in ids {
        if stmt.exists((scope_kind, artifact_id, branch, id.as_str(), at.value()))? {
            open.push(id.clone());
        }
    }
    Ok(open)
}

/// The `?5` facet vector of one identity whose window holds `?6`, with its
/// start: one primary-key seek, as [`VECTOR_OPEN_AT_SQL`].
const OPEN_VECTOR_AT_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start, embedding FROM node_embeddings
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
       AND facet = ?5 AND snapshot_start <= ?6 AND (",
    w::open!(),
    " OR snapshot_end > ?6)
     LIMIT 1"
));

/// The `facet` vector each of `ids` held in `scope` at `at`; none when the
/// store has no vector table. A stored vector that is not whole `f32`
/// components comes back with no components.
fn open_vectors_at_on(
    conn: &Connection,
    layout: Layout,
    scope: &Scope,
    facet: EmbeddingFacet,
    ids: &[NodeId],
    at: Snapshot,
) -> Result<Vec<OpenVector>, SqliteError> {
    if !node_embeddings_table_present(conn)? {
        return Ok(Vec::new());
    }
    let (scope_kind, artifact_id, branch) = scope_columns(scope);
    let mut stmt = conn.prepare(OPEN_VECTOR_AT_SQL.get(layout))?;
    let mut open = Vec::new();
    for id in ids {
        let mut rows = stmt.query((
            scope_kind,
            artifact_id,
            branch,
            id.as_str(),
            facet.as_str(),
            at.value(),
        ))?;
        if let Some(row) = rows.next()? {
            let snapshot_start: i64 = row.get(0)?;
            let bytes: Vec<u8> = row.get(1)?;
            open.push(OpenVector {
                node_id: id.clone(),
                snapshot_start: Snapshot::new(snapshot_start),
                embedding: embedding_from_bytes(&bytes),
            });
        }
    }
    Ok(open)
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
///
/// The node id and facet stay the stored strings. The sweep only compares,
/// names and updates them, so a row whose id this build cannot parse (a
/// migrated legacy row) is still swept rather than stopping the store.
struct BoundedEmbeddingWindow {
    node_id: String,
    facet: String,
    snapshot_start: i64,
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

impl BoundedEmbeddingWindow {
    fn key(&self) -> EmbeddingRowKey {
        (
            self.node_id.clone(),
            self.facet.clone(),
            self.snapshot_start,
        )
    }
}

/// One open embedding row's identity as stored: node id, facet, start.
type EmbeddingRowKey = (String, String, i64);

/// One open embedding row the open-time sweep left as it is, because its
/// history is corrupt. A write that closes its node still refuses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefusedEmbeddingRow {
    pub scope_kind: String,
    pub artifact_id: String,
    pub branch: String,
    /// The node id as stored, which may not parse.
    pub node_id: String,
    pub facet: String,
    pub snapshot_start: i64,
    /// Why the sweep could not retire or keep it.
    pub reason: String,
}

impl std::fmt::Display for RefusedEmbeddingRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{} {}@{} node {} facet {} at {}: {}",
            self.scope_kind,
            self.artifact_id,
            self.branch,
            self.node_id,
            self.facet,
            self.snapshot_start,
            self.reason
        )
    }
}

/// What the open-time embedding sweep could not repair. The store opens
/// anyway: one corrupt row must not take the board or the corpus down. Each
/// row stays open, and a write that closes its node refuses loud.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EmbeddingSweepWarning {
    /// Every refused row, none left out. Empty when the sweep failed.
    pub refused: Vec<RefusedEmbeddingRow>,
    /// The error that stopped the sweep, when one did. Its transaction rolled
    /// back, so no row was retired by that open, and rows it would have
    /// refused are not listed.
    pub failure: Option<String>,
}

impl std::fmt::Display for EmbeddingSweepWarning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(failure) = &self.failure {
            return write!(
                f,
                "the open-time embedding sweep failed and was rolled back, so this open \
                 retired no orphan embedding row: {failure}"
            );
        }
        write!(
            f,
            "{} open embedding row(s) have corrupt history and were left open; \
             a write that closes their node refuses until they are repaired:",
            self.refused.len()
        )?;
        for row in &self.refused {
            write!(f, " [{row}]")?;
        }
        Ok(())
    }
}

/// What one sweep did. Only the open-time sweep refuses a row into
/// `refused`; a write's sweep returns that refusal as its error instead.
#[derive(Debug, Default)]
pub(crate) struct SweepOutcome {
    pub(crate) retired: usize,
    pub(crate) refused: Vec<RefusedEmbeddingRow>,
}

impl SweepOutcome {
    /// The warning a store opened with, `None` when nothing was refused.
    pub(crate) fn warning(&self) -> Option<EmbeddingSweepWarning> {
        (!self.refused.is_empty()).then(|| EmbeddingSweepWarning {
            refused: self.refused.clone(),
            failure: None,
        })
    }
}

/// The candidate read [`open_embedding_windows_with_bounding_node`] runs,
/// with `$identity` narrowing it to one `node_id` or to none.
macro_rules! open_embedding_windows_sql {
    ($w:ident, $identity:literal) => {
        concat!(
            "SELECT e.node_id, e.snapshot_start, n.node_id IS NOT NULL,
                    n.snapshot_start, n.snapshot_end, e.facet
             FROM node_embeddings AS e
             LEFT JOIN nodes AS n
               ON n.scope_kind = e.scope_kind
              AND n.artifact_id = e.artifact_id
              AND n.branch = e.branch
              AND n.node_id = e.node_id
              AND n.snapshot_start <= e.snapshot_start
              AND (",
            $w::open!("n."),
            "
                   OR n.snapshot_end < 0
                   OR e.snapshot_start < n.snapshot_end)
             WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3",
            $identity,
            "
               AND ",
            $w::open!("e."),
            "
             ORDER BY e.node_id, e.facet, e.snapshot_start, n.snapshot_start"
        )
    };
}

/// The candidate read over every open embedding of a scope: the open-time
/// sweep only.
pub(crate) const OPEN_EMBEDDING_WINDOWS_SQL: PerLayout =
    per_layout!(|w| open_embedding_windows_sql!(w, ""));

/// The candidate read over one identity's open embeddings: what a write's
/// sweep runs, once per identity it closed. Seeks the primary key, whose
/// fourth column is `node_id`, so its work does not grow with the scope.
pub(crate) const OPEN_EMBEDDING_WINDOWS_OF_NODE_SQL: PerLayout =
    per_layout!(|w| open_embedding_windows_sql!(w, "\n               AND e.node_id = ?4"));

/// THE orphan query, in one place: the open `node_embeddings` rows of the
/// scope triple, or of one identity in it, each correlated to the single node
/// window containing its start.
///
/// Carries no row bound: a bounded read would make the sweep and its
/// verification agree on a lie above the bound. Carries no aggregate either:
/// one-to-one is ENFORCED here, so no set reaches the caller for a wrong
/// element to be picked from.
///
/// The join is one-to-one only while node windows for one identity are
/// non-overlapping, and the `nodes` primary key does not give that: it forbids
/// duplicate STARTS. So an embedding matching MORE THAN ONE window is put in
/// `multiplied`, naming both, and never in `bounded` twice: picking among the
/// duplicates would classify one row as both live and retired and commit the
/// result silently, and no selection rule can be right when the windows
/// themselves are corrupt. The caller refuses it.
///
/// A NEGATIVE `snapshot_end` does not terminate a window, because it is not a
/// valid endpoint; it is corruption, surfaced to the caller instead of making
/// the embedding look unparented.
///
/// # Errors
/// [`SqliteError::Backend`] on a read failure.
fn open_embedding_windows_with_bounding_node(
    tx: &Connection,
    scope: &LayoutScope<'_>,
    identity: Option<&NodeId>,
    bounded: &mut Vec<BoundedEmbeddingWindow>,
    multiplied: &mut BTreeMap<EmbeddingRowKey, String>,
) -> Result<(), SqliteError> {
    let LayoutScope {
        layout,
        scope_kind,
        artifact_id,
        branch,
    } = *scope;
    // Cached: a write runs this once per identity it closed, and the statement
    // cache is sized for it (`crate::apply::APPLY_STATEMENTS`).
    match identity {
        Some(id) => {
            let mut stmt = tx.prepare_cached(OPEN_EMBEDDING_WINDOWS_OF_NODE_SQL.get(layout))?;
            let rows = stmt.query((scope_kind, artifact_id, branch, id.as_str()))?;
            classify_bounded_rows(rows, bounded, multiplied)
        }
        None => {
            let mut stmt = tx.prepare(OPEN_EMBEDDING_WINDOWS_SQL.get(layout))?;
            let rows = stmt.query((scope_kind, artifact_id, branch))?;
            classify_bounded_rows(rows, bounded, multiplied)
        }
    }
}

/// Appends one candidate read's rows to `bounded`, and each embedding that
/// lies inside more than one node window to `multiplied`, with the first two
/// windows it matched.
fn classify_bounded_rows(
    mut rows: Rows<'_>,
    bounded: &mut Vec<BoundedEmbeddingWindow>,
    multiplied: &mut BTreeMap<EmbeddingRowKey, String>,
) -> Result<(), SqliteError> {
    // Keyed on the embedding row's identity, NOT on adjacency: a comparison
    // against the previous row only sees duplicates the row order happens to
    // place together, so it would miss two multiplied embeddings whose matches
    // interleave. Scoped to THIS embedding's start — an identity holding several
    // windows is the ordinary multi-generation case and stays legal.
    let mut seen: BTreeMap<EmbeddingRowKey, usize> = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let candidate = BoundedEmbeddingWindow {
            node_id: row.get::<_, String>(0)?,
            facet: row.get::<_, String>(5)?,
            snapshot_start: row.get::<_, i64>(1)?,
            bounded: row.get::<_, i64>(2)? != 0,
            node_open: row.get::<_, Option<i64>>(3)?,
            node_close: crate::window::end_from_stored(row.get(4)?),
        };
        let key = candidate.key();
        if let Some(prior) = seen.get(&key).map(|index| &bounded[*index]) {
            let detail = format!(
                "open embedding row at {} lies inside more than one node window: {} and {}",
                candidate.snapshot_start,
                describe_node_window(prior),
                describe_node_window(&candidate)
            );
            multiplied.entry(key).or_insert(detail);
            continue;
        }
        seen.insert(key, bounded.len());
        bounded.push(candidate);
    }
    Ok(())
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

/// The verification read [`open_embeddings_without_live_node`] runs, with
/// `$identity` narrowing it to one `node_id` or to none.
macro_rules! open_embeddings_without_live_node_sql {
    ($w:ident, $identity:literal) => {
        concat!(
            "SELECT e.node_id, e.snapshot_start, e.facet
             FROM node_embeddings AS e
             WHERE e.scope_kind = ?1 AND e.artifact_id = ?2 AND e.branch = ?3",
            $identity,
            "
               AND ",
            $w::open!("e."),
            "
               AND NOT EXISTS (
                 SELECT 1 FROM nodes AS n
                 WHERE n.scope_kind = e.scope_kind
                   AND n.artifact_id = e.artifact_id
                   AND n.branch = e.branch
                   AND n.node_id = e.node_id
                   AND ",
            $w::open!("n."),
            "
                   AND n.snapshot_start <= e.snapshot_start
               )"
        )
    };
}

/// The verification read over every open embedding of a scope: the open-time
/// sweep only.
pub(crate) const OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_SQL: PerLayout =
    per_layout!(|w| open_embeddings_without_live_node_sql!(w, ""));

/// The verification read over one identity's open embeddings: what a write's
/// sweep runs, once per identity it closed.
pub(crate) const OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_OF_NODE_SQL: PerLayout = per_layout!(
    |w| open_embeddings_without_live_node_sql!(w, "\n               AND e.node_id = ?4")
);

/// Every open embedding row in the scope triple, or of one identity in it,
/// that NO open node window covers — the verification read, deliberately a
/// different shape from the sweep's own query.
///
/// A different SHAPE, not the sweep's query renamed: an anti-join over OPEN
/// node windows rather than a correlation to the bounding one, so it can
/// observe a row that query never returned. It DOES reuse the `snapshot_start`
/// comparison, deliberately — that comparison is what makes the check
/// generation-aware, and dropping it would pass any row whose identity is live
/// at HEAD however stale the embedding's own generation.
///
/// What it cannot see: rows outside this scope triple, or outside the identity
/// when one is given; the difference between
/// an embedding covered by its OWN generation and one covered by a later window
/// that happens to start at or before it; and — the blind spot it SHARES with
/// the sweep — a row multiplied by OVERLAPPING node windows, whose overlapping
/// OPEN window satisfies this `NOT EXISTS`. That shape never reaches here:
/// [`open_embedding_windows_with_bounding_node`] refuses it before any
/// classification runs.
///
/// # Errors
/// [`SqliteError::Backend`] on a read failure.
fn open_embeddings_without_live_node(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    identity: Option<&NodeId>,
    uncovered: &mut Vec<EmbeddingRowKey>,
) -> Result<(), SqliteError> {
    match identity {
        Some(id) => {
            let mut stmt =
                tx.prepare_cached(OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_OF_NODE_SQL.get(layout))?;
            let rows = stmt.query((scope_kind, artifact_id, branch, id.as_str()))?;
            collect_uncovered(rows, uncovered)
        }
        None => {
            let mut stmt = tx.prepare(OPEN_EMBEDDINGS_WITHOUT_LIVE_NODE_SQL.get(layout))?;
            let rows = stmt.query((scope_kind, artifact_id, branch))?;
            collect_uncovered(rows, uncovered)
        }
    }
}

/// Appends one verification read's rows to `uncovered`.
fn collect_uncovered(
    mut rows: Rows<'_>,
    uncovered: &mut Vec<EmbeddingRowKey>,
) -> Result<(), SqliteError> {
    while let Some(row) = rows.next()? {
        uncovered.push((
            row.get::<_, String>(0)?,
            row.get::<_, String>(2)?,
            row.get::<_, i64>(1)?,
        ));
    }
    Ok(())
}

/// Which open embeddings one sweep reads.
#[derive(Clone, Copy)]
enum SweepReach<'a> {
    /// The identities whose node windows the caller's write closed.
    Closed(&'a [NodeId]),
    /// Every open embedding of the scope: the open-time sweep only.
    WholeScope,
}

/// Whether one sweep retires what it finds or only counts it.
#[derive(Clone, Copy, PartialEq, Eq)]
enum SweepWrites {
    Retire,
    /// Reads only: `retired` counts the rows a retiring sweep would update.
    /// While that count is zero, every other field is what a retiring sweep
    /// returns, since it would write nothing either.
    CountOnly,
}

/// Retires the embedding windows of the node windows THIS write closed,
/// inside the caller's committed write transaction.
///
/// `closed` is every identity whose node window the caller's write closed in
/// this scope triple. The sweep reads only those identities' embeddings, so a
/// write's cost follows what it changed, never how many vectors the scope
/// holds. An empty `closed` reads nothing. A caller that cannot name its
/// closed identities must not pass an empty list: it calls
/// [`sweep_every_orphan_embedding_window`] and says why. An orphan a write did
/// NOT make, left by an older build, is the open-time sweep's
/// ([`sweep_orphan_embedding_windows_at_open`]), never a write's.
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
/// Every candidate read runs before any retirement, and every verification
/// read after the last, so a row reopened by a retirement is still seen.
///
/// Ends with a VERIFICATION READ of a DIFFERENT shape
/// ([`open_embeddings_without_live_node`]) over the same identities, so a row
/// this sweep's own query never returned still becomes a loud rollback. Rows
/// deliberately deferred to a GDD overlay's lifecycle are the one exemption,
/// and they are named rather than re-derived.
///
/// # Errors
/// [`SqliteError::CasDrift`], rolling the caller's whole transaction back, on an
/// embedding no node window bounds, an embedding inside MORE THAN ONE node
/// window, a corrupt negative bounding close, a row that changed underfoot, or
/// any uncovered row surviving the sweep.
/// [`SqliteError::Backend`] on a driver failure.
pub(crate) fn sweep_orphan_embedding_windows(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    closed: &[NodeId],
) -> Result<usize, SqliteError> {
    let outcome = sweep_embedding_windows(
        tx,
        layout,
        scope_kind,
        artifact_id,
        branch,
        SweepReach::Closed(closed),
        SweepWrites::Retire,
    )?;
    Ok(outcome.retired)
}

/// The sweep over EVERY open embedding of the scope triple, for a route that
/// cannot name the identities it closed. No write route uses it today; the
/// open-time sweep does.
///
/// It never stops on one bad row. A row inside more than one node window, a
/// row whose bounding close is negative, a row that changed underfoot, and a
/// row still uncovered after the sweep are each left as they are and returned
/// in [`SweepOutcome::refused`]; the rest of the scope is swept. A write that
/// closes such a row's node still refuses it, through
/// [`sweep_orphan_embedding_windows`].
///
/// Leaves an open embedding no node window bounds as it is, and does not
/// report it: there is no close to retire it at, and the pre-window migration
/// backfills such rows for the embedding writer to supersede.
///
/// # Errors
/// [`SqliteError::Backend`] on a driver failure.
pub(crate) fn sweep_every_orphan_embedding_window(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
) -> Result<SweepOutcome, SqliteError> {
    sweep_embedding_windows(
        tx,
        layout,
        scope_kind,
        artifact_id,
        branch,
        SweepReach::WholeScope,
        SweepWrites::Retire,
    )
}

/// Runs [`sweep_every_orphan_embedding_window`] over every scope that holds an
/// open embedding, in one `IMMEDIATE` transaction, as the store opens.
///
/// A store an older build wrote may hold orphans that build's writes left;
/// a write here reads only what it closed, so this is what makes such a store
/// whole. Its cost is one read of every open embedding, once per open.
///
/// A retirement here changes an artifact's state as a write does, so each
/// artifact scope that retired a row has its mutation epoch bumped, and a
/// scope that retired nothing keeps its epoch. The corpus scope carries no
/// epoch.
///
/// Rows it cannot repair do not stop the store opening: they come back in
/// [`SweepOutcome::refused`] for the caller to warn about.
///
/// A read-only pass runs first, so a store with nothing to retire takes no
/// write lock: its outcome is the one the locked sweep would return. Only a
/// store with a row to retire, or a pass that failed, runs the locked sweep.
///
/// # Errors
/// Any error ends the sweep, and dropping the transaction rolls it back:
/// [`SqliteError::Backend`] on a driver failure or a badly typed row; an
/// artifact scope whose stored id this build refuses, or whose epoch cannot
/// advance, when it retired a row. [`embedding_sweep_at_open`] turns it into
/// the open's warning.
pub(crate) fn sweep_orphan_embedding_windows_at_open(
    conn: &mut Connection,
    layout: Layout,
) -> Result<SweepOutcome, SqliteError> {
    if !node_embeddings_table_present(conn)? {
        return Ok(SweepOutcome::default());
    }
    let counted = {
        // Deferred, and it only reads: one snapshot, no write lock.
        let read = conn.transaction_with_behavior(TransactionBehavior::Deferred)?;
        let counted = sweep_open_scopes(&read, layout, SweepWrites::CountOnly);
        read.rollback()?;
        counted
    };
    if let Ok(outcome) = counted
        && outcome.retired == 0
    {
        return Ok(outcome);
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let outcome = sweep_open_scopes(&tx, layout, SweepWrites::Retire)?;
    tx.commit()?;
    Ok(outcome)
}

/// Every scope that holds an open vector row, in a fixed order, as
/// [`sweep_open_scopes`] reads them.
pub(crate) const OPEN_EMBEDDING_SCOPES_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT DISTINCT scope_kind, artifact_id, branch FROM node_embeddings
                 WHERE ",
    w::open!(),
    "
                 ORDER BY scope_kind, artifact_id, branch"
));

/// The open-time sweep's body over every scope holding an open embedding,
/// inside the caller's transaction.
fn sweep_open_scopes(
    tx: &Connection,
    layout: Layout,
    writes: SweepWrites,
) -> Result<SweepOutcome, SqliteError> {
    let scopes: Vec<(String, String, String)> = {
        // Ordered so the scopes sweep, and fail, in the same order every open.
        let mut stmt = tx.prepare(OPEN_EMBEDDING_SCOPES_SQL.get(layout))?;
        let rows = stmt.query_map((), |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
            ))
        })?;
        rows.collect::<Result<_, rusqlite::Error>>()?
    };
    let mut outcome = SweepOutcome::default();
    for (scope_kind, artifact_id, branch) in &scopes {
        let swept = match writes {
            SweepWrites::Retire => {
                sweep_every_orphan_embedding_window(tx, layout, scope_kind, artifact_id, branch)?
            }
            SweepWrites::CountOnly => sweep_embedding_windows(
                tx,
                layout,
                scope_kind,
                artifact_id,
                branch,
                SweepReach::WholeScope,
                SweepWrites::CountOnly,
            )?,
        };
        if writes == SweepWrites::Retire && swept.retired > 0 && scope_kind == "artifact" {
            let artifact = hylla_model::ArtifactRef::new(artifact_id.as_str(), branch.as_str())?;
            bump_mutation_epoch(tx, &artifact)?;
        }
        outcome.retired += swept.retired;
        outcome.refused.extend(swept.refused);
    }
    Ok(outcome)
}

/// The open-time sweep as an open runs it: no fault in the data fails the
/// open. Its refused rows, or the error that stopped it, become the one
/// warning the store holds; `None` when it repaired everything. A write that
/// closes an affected node still runs its own sweep and refuses loud.
///
/// # Errors
/// A held lock, or a step that lost its result code, returns as the error, so
/// the open's declared lock retry runs: a rival writer is not a fault here.
pub(crate) fn embedding_sweep_at_open(
    conn: &mut Connection,
    layout: Layout,
) -> Result<Option<EmbeddingSweepWarning>, SqliteError> {
    match sweep_orphan_embedding_windows_at_open(conn, layout) {
        Ok(outcome) => Ok(outcome.warning()),
        Err(error) if crate::contention::retries(&error) => Err(error),
        Err(error) => Ok(Some(EmbeddingSweepWarning {
            refused: Vec::new(),
            failure: Some(error.to_string()),
        })),
    }
}

/// The caller's own id for a row a write's sweep read. Every such row was read
/// by one of those ids, so a stored string is parsed only if none matches.
fn closed_identity(identities: &BTreeSet<&NodeId>, raw: &str) -> Result<NodeId, SqliteError> {
    match identities.iter().find(|id| id.as_str() == raw) {
        Some(id) => Ok((*id).clone()),
        None => parse_node_id(raw),
    }
}

/// One row this sweep cannot repair. A write's sweep refuses it, rolling the
/// write back; the open-time sweep records it and leaves the row as it is.
fn refuse_row(
    reach: SweepReach<'_>,
    identities: &BTreeSet<&NodeId>,
    scope: (&str, &str, &str),
    key: &EmbeddingRowKey,
    detail: String,
    refused: &mut Vec<RefusedEmbeddingRow>,
) -> Result<(), SqliteError> {
    match reach {
        SweepReach::Closed(_) => Err(SqliteError::CasDrift {
            id: closed_identity(identities, &key.0)?,
            cause: CasDriftCause::CorruptHistory,
            detail,
        }),
        SweepReach::WholeScope => {
            refused.push(RefusedEmbeddingRow {
                scope_kind: scope.0.to_owned(),
                artifact_id: scope.1.to_owned(),
                branch: scope.2.to_owned(),
                node_id: key.0.clone(),
                facet: key.1.clone(),
                snapshot_start: key.2,
                reason: detail,
            });
            Ok(())
        }
    }
}

fn sweep_embedding_windows(
    tx: &Connection,
    layout: Layout,
    scope_kind: &str,
    artifact_id: &str,
    branch: &str,
    reach: SweepReach<'_>,
    writes: SweepWrites,
) -> Result<SweepOutcome, SqliteError> {
    let identities: BTreeSet<&NodeId> = match reach {
        SweepReach::Closed(closed) => closed.iter().collect(),
        SweepReach::WholeScope => BTreeSet::new(),
    };
    let mut outcome = SweepOutcome::default();
    if matches!(reach, SweepReach::Closed(_)) && identities.is_empty() {
        return Ok(outcome);
    }
    if !node_embeddings_table_present(tx)? {
        return Ok(outcome);
    }
    let scope = (scope_kind, artifact_id, branch);
    let layout_scope = LayoutScope {
        layout,
        scope_kind,
        artifact_id,
        branch,
    };

    let mut candidates: Vec<BoundedEmbeddingWindow> = Vec::new();
    let mut multiplied: BTreeMap<EmbeddingRowKey, String> = BTreeMap::new();
    match reach {
        SweepReach::Closed(_) => {
            for id in identities.iter().copied() {
                open_embedding_windows_with_bounding_node(
                    tx,
                    &layout_scope,
                    Some(id),
                    &mut candidates,
                    &mut multiplied,
                )?;
            }
        }
        SweepReach::WholeScope => open_embedding_windows_with_bounding_node(
            tx,
            &layout_scope,
            None,
            &mut candidates,
            &mut multiplied,
        )?,
    }
    if candidates.is_empty() {
        return Ok(outcome);
    }

    // Rows the verification read may still find open, each for a named reason.
    let mut exempt: BTreeSet<EmbeddingRowKey> = BTreeSet::new();
    for (key, detail) in multiplied {
        refuse_row(
            reach,
            &identities,
            scope,
            &key,
            detail,
            &mut outcome.refused,
        )?;
        exempt.insert(key);
    }
    for candidate in &candidates {
        let key = candidate.key();
        // Refused above as multiplied: never stamped from one of its windows.
        if exempt.contains(&key) {
            continue;
        }
        if !candidate.bounded {
            if matches!(reach, SweepReach::WholeScope) {
                exempt.insert(key);
                continue;
            }
            return Err(SqliteError::CasDrift {
                id: closed_identity(&identities, &candidate.node_id)?,
                cause: CasDriftCause::CorruptHistory,
                detail: format!(
                    "open embedding row at {}, with no node window containing that snapshot",
                    candidate.snapshot_start
                ),
            });
        }
        // An open bounding window makes this the LIVE generation: retiring it
        // would be a worse defect than the leak the sweep exists to close.
        let Some(close_value) = candidate.node_close else {
            continue;
        };
        if close_value < 0 {
            refuse_row(
                reach,
                &identities,
                scope,
                &key,
                format!("bounding node window carries the corrupt close {close_value}"),
                &mut outcome.refused,
            )?;
            exempt.insert(key);
            continue;
        }
        // Separate from the refusal above: a GDD overlay's promote/reconcile
        // lifecycle owns its durable vector state, so its close is legitimate
        // and simply not this sweep's to stamp.
        if crate::apply::is_gdd_working_band(Snapshot::new(close_value)) {
            exempt.insert(key);
            continue;
        }
        if writes == SweepWrites::CountOnly {
            outcome.retired += 1;
            continue;
        }

        let changed = returned_rows(
            tx,
            crate::embedding_rows::CLOSE_SWEPT_SQL.get(layout),
            (
                scope_kind,
                artifact_id,
                branch,
                candidate.node_id.as_str(),
                candidate.facet.as_str(),
                candidate.snapshot_start,
                close_value,
            ),
        )?;
        if changed == 1 {
            outcome.retired += 1;
        } else {
            refuse_row(
                reach,
                &identities,
                scope,
                &key,
                format!("orphan embedding row changed during sweep ({changed} rows matched)"),
                &mut outcome.refused,
            )?;
            exempt.insert(key);
        }
    }

    let mut survivors = Vec::new();
    match reach {
        SweepReach::Closed(_) => {
            for id in identities.iter().copied() {
                open_embeddings_without_live_node(
                    tx,
                    layout,
                    scope_kind,
                    artifact_id,
                    branch,
                    Some(id),
                    &mut survivors,
                )?;
            }
        }
        SweepReach::WholeScope => open_embeddings_without_live_node(
            tx,
            layout,
            scope_kind,
            artifact_id,
            branch,
            None,
            &mut survivors,
        )?,
    }
    let total = survivors.len();
    for survivor in survivors.iter().filter(|row| !exempt.contains(*row)) {
        refuse_row(
            reach,
            &identities,
            scope,
            survivor,
            format!("{total} open embedding rows still lack a live node after the sweep"),
            &mut outcome.refused,
        )?;
    }
    Ok(outcome)
}

impl SqliteStorage {
    /// Exact nearest neighbours: every open row in scope is scored, so a
    /// result shorter than `k` means the scope holds fewer than `k` nodes.
    async fn exact_top_k(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
    ) -> Result<Vec<SearchHit>, StorageError> {
        let this = self.clone();
        let embedding = embedding.to_vec();
        let scope = scope.cloned();
        self.conn
            .with_read(move |conn| this.exact_top_k_on(conn, &embedding, k, scope.as_ref()))
            .await
            .map_err(StorageError::from)
    }

    /// Scores only a compatible generation, in the same read transaction as its state.
    /// `None` means the query's generation is unavailable, not an empty ranking.
    ///
    /// # Errors
    /// Returns a storage error if the state or vector scan cannot be read.
    pub async fn board_vector_snapshot(
        &self,
        scope: &Scope,
        embedding: &[f32],
        k: NonZeroU32,
        generation: Option<&str>,
    ) -> Result<Option<Vec<SearchHit>>, StorageError> {
        let generation = generation.map(str::to_owned);
        let this = self.clone();
        let scope = scope.clone();
        let embedding = embedding.to_vec();
        self.conn
            .with_read(move |conn| {
                let state = crate::board_embed_state::scan_state(conn, &scope)?;
                if let Some(stored) = state.generation.as_deref()
                    && (!state.vectors_valid || generation.as_deref() != Some(stored))
                {
                    return Ok(None);
                }
                this.exact_top_k_on(conn, &embedding, k, Some(&scope))
                    .map(Some)
            })
            .await
            .map_err(StorageError::from)
    }

    fn exact_top_k_on(
        &self,
        conn: &Connection,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
    ) -> Result<Vec<SearchHit>, SqliteError> {
        let layout = self.layout();
        let (query, where_clause, scope_params) =
            self.vector_query_parts(conn, embedding, scope)?;
        // Lock files and their packages are never embedded; a vector an older
        // build left on one still never answers a search. The clause reads the
        // kind of the node row the join already fetched, before the `LIMIT`.
        // Numbered after the scope parameters, since an anonymous `?` here
        // could be numbered onto `?2`.
        let mut exclusion = Vec::new();
        let mut exclusion_params = Vec::new();
        let mut next = 3 + scope_params.len();
        for prefix in hylla_model::LOCK_GRAPH_KIND_PREFIXES {
            exclusion.push(format!(
                "AND (m.kind IS NULL OR NOT (m.kind >= ?{next} AND m.kind < ?{}))",
                next + 1
            ));
            exclusion_params.push(Value::Text(prefix.to_owned()));
            exclusion_params.push(Value::Text(format!("{prefix}\u{10FFFF}")));
            next += 2;
        }
        let exclusion = exclusion.join(" ");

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
                            {COS_DISTANCE_FN}(n.embedding, ?1) AS distance
                     FROM node_embeddings n
                     WHERE {where_clause}
                 )
             ) AS scored
             LEFT JOIN nodes m
               ON m.scope_kind = scored.scope_kind AND m.artifact_id = scored.artifact_id
              AND m.branch = scored.branch AND m.node_id = scored.node_id
              AND {m_open}
             WHERE scored.facet_rank = 1 {exclusion}
             ORDER BY scored.distance ASC NULLS LAST, scored.facet ASC,
                      scored.scope_kind ASC, scored.artifact_id ASC, scored.branch ASC,
                      scored.node_id ASC
             LIMIT ?2",
            m_open = EXACT_TOP_K_M_OPEN.get(layout)
        );
        let mut params: Vec<Value> = vec![Value::Blob(query), Value::Integer(i64::from(k.get()))];
        params.extend(scope_params);
        params.extend(exclusion_params);

        let mut stmt = conn.prepare(&sql)?;
        let mut rows = stmt.query(rusqlite::params_from_iter(params))?;
        let mut out = Vec::new();
        while let Some(row) = rows.next()? {
            out.push(embedding_row_to_hit(row)?);
        }
        Ok(out)
    }

    /// Validates the query width, and returns the query in its stored form
    /// with the HEAD + scope filter and that filter's parameters.
    fn vector_query_parts(
        &self,
        conn: &Connection,
        embedding: &[f32],
        scope: Option<&Scope>,
    ) -> Result<(Vec<u8>, String, Vec<Value>), SqliteError> {
        let layout = self.layout();
        let dim = self.require_vector_ready(conn)?;
        if embedding.len() != dim {
            return Err(SqliteError::EmbeddingDimensionMismatch {
                expected: dim,
                actual: embedding.len(),
            });
        }

        // HEAD-only (WG6): a superseded vector never surfaces at HEAD.
        // Scope binds explicitly at `?3..=?5` because `?1` (query) and `?2`
        // (`k`) may appear after this clause in the SQL, where an anonymous `?`
        // would be numbered onto them.
        let mut clauses = vec![VECTOR_HEAD_SQL.get(layout).to_string()];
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
            embedding_bytes(embedding),
            clauses.join(" AND "),
            scope_params,
        ))
    }
}

#[async_trait]
impl VectorIndex for SqliteStorage {
    /// The CONFIGURED width. The `Storage::vector` probe only yields this
    /// `VectorIndex` once a width is set, so the configured value is always
    /// present here.
    fn dim(&self) -> NonZeroU32 {
        self.embedding_dim()
            .expect("vector() returns Some(&dyn VectorIndex) only when a width is configured")
    }

    /// Returns the `k` nearest [`SearchHit`]s to `embedding`, optionally
    /// restricted to `scope`, each node once at its nearer facet.
    /// [`VectorSearchMode::Exact`] scans every open row.
    /// [`VectorSearchMode::Approximate`] is refused before the connection is
    /// touched: an exact scan answering it would report exact hits under a
    /// mode the caller declared approximate.
    ///
    /// # Errors
    /// Returns [`StorageError::Backend`] wrapping the typed, downcastable
    /// [`SqliteError`] cause in every case:
    /// [`SqliteError::ApproximateSearchUnavailable`] for the approximate mode;
    /// [`SqliteError::EmbeddingDimensionMismatch`] if `embedding.len() !=` the
    /// configured width — rejected loudly rather than silently padded or
    /// truncated, which would corrupt cosine-distance semantics;
    /// [`SqliteError::VectorNotConfigured`] if no width is set;
    /// [`SqliteError::VectorSchemaMissing`] if the width is configured but the
    /// table DDL never ran (configure-after-ensure); or [`SqliteError::Backend`]
    /// on a query failure, including a stored vector the distance function
    /// refuses as malformed.
    async fn top_k_in(
        &self,
        embedding: &[f32],
        k: NonZeroU32,
        scope: Option<&Scope>,
        mode: VectorSearchMode,
    ) -> Result<Vec<SearchHit>, StorageError> {
        match mode {
            VectorSearchMode::Exact => self.exact_top_k(embedding, k, scope).await,
            VectorSearchMode::Approximate { .. } => {
                Err(SqliteError::ApproximateSearchUnavailable.into())
            }
        }
    }

    async fn vectorless_node_count(
        &self,
        scope: Option<&Scope>,
    ) -> Result<Option<u64>, StorageError> {
        let sql = vectorless_count_sql(scope.is_some(), self.layout());
        let scope = scope.cloned();
        self.conn
            .with_read(move |conn| {
                let count: Option<i64> = match scope.as_ref() {
                    Some(scope) => conn.query_row(sql, scope_columns(scope), |row| row.get(0))?,
                    None => conn.query_row(sql, [], |row| row.get(0))?,
                };
                count.map(crate::reads::row_count).transpose()
            })
            .await
            .map_err(StorageError::from)
    }

    /// One primary-key lookup per id; see [`VECTOR_OPEN_AT_SQL`].
    ///
    /// # Errors
    /// [`StorageError::Backend`] wrapping the driver failure.
    async fn vectors_open_at(
        &self,
        scope: &Scope,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<NodeId>, StorageError> {
        let layout = self.layout();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let scope = scope.clone();
        let ids = ids.to_vec();
        self.conn
            .with_read(move |conn| vectors_open_at_on(conn, layout, &scope, &ids, at))
            .await
            .map_err(StorageError::from)
    }

    /// One primary-key lookup per id; see [`OPEN_VECTOR_AT_SQL`].
    ///
    /// # Errors
    /// [`StorageError::Backend`] wrapping the driver failure.
    async fn open_vectors_at(
        &self,
        scope: &Scope,
        facet: EmbeddingFacet,
        ids: &[NodeId],
        at: Snapshot,
    ) -> Result<Vec<OpenVector>, StorageError> {
        let layout = self.layout();
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let scope = scope.clone();
        let ids = ids.to_vec();
        self.conn
            .with_read(move |conn| open_vectors_at_on(conn, layout, &scope, facet, &ids, at))
            .await
            .map_err(StorageError::from)
    }

    /// Exact, all-or-none terminal embedding batch through the public port.
    ///
    /// # Errors
    /// See [`SqliteStorage::apply_embedding_outcomes`].
    async fn apply_embedding_outcomes(
        &self,
        scope: &Scope,
        writes: Vec<EmbeddingWrite>,
    ) -> Result<EmbeddingApplyReport, StorageError> {
        SqliteStorage::apply_embedding_outcomes(self, scope, writes)
            .await
            .map_err(StorageError::from)
    }

    async fn apply_embedding_outcomes_before(
        &self,
        scope: &Scope,
        writes: Vec<EmbeddingWrite>,
        deadline: std::time::Instant,
    ) -> Result<Option<EmbeddingApplyReport>, StorageError> {
        self.apply_embedding_outcomes_admitting(scope, writes, Some(deadline))
            .await
            .map_err(StorageError::from)
    }
}

/// CASE skips the node count as soon as the existence probe finds an open vector.
fn vectorless_count_sql(scoped: bool, layout: Layout) -> &'static str {
    macro_rules! count_if_vectorless {
        ($filter:literal) => {
            per_layout!(|w| concat!(
                "SELECT CASE WHEN EXISTS (SELECT 1 FROM node_embeddings WHERE ",
                $filter,
                w::open!(),
                ") THEN NULL ELSE (SELECT count(*) FROM nodes WHERE ",
                $filter,
                w::open!(),
                ") END"
            ))
        };
    }
    const SCOPED: PerLayout =
        count_if_vectorless!("scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND ");
    const ALL: PerLayout = count_if_vectorless!("");
    if scoped {
        SCOPED.get(layout)
    } else {
        ALL.get(layout)
    }
}

/// The open node row a vector write checks against, as
/// `write_prevalidated_embedding_outcomes` reads it.
pub(crate) const EMBEDDING_TARGET_ROW_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start, locator_json,
                            CAST(kind AS BLOB) AS kind,
                            CAST(name AS BLOB) AS name,
                            CAST(content AS BLOB) AS content,
                            enrichment_status,
                            length(trim(json_extract(enrichment_json, '$.summary')))
                     FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND ",
    w::open!()
));

/// The start of one facet's open vector row, as
/// `write_prevalidated_embedding_outcomes` reads it.
pub(crate) const OPEN_VECTOR_START_SQL: PerLayout = per_layout!(|w| concat!(
    "SELECT snapshot_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND ",
    w::open!()
));

/// Rewrites one facet's open vector in place, as
/// `write_prevalidated_embedding_outcomes` runs it.
pub(crate) const REWRITE_OPEN_VECTOR_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE node_embeddings SET embedding = ?6
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND facet = ?5 AND ",
    w::open!()
));

/// Clears the content reject flag of a node's open row, as
/// `write_prevalidated_embedding_outcomes` runs it.
pub(crate) const CLEAR_EMBEDDING_REJECT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes SET embedding_rejected = 0
                                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                                   AND node_id = ?4 AND snapshot_start = ?5
                                   AND ",
    w::open!(),
    "
                                 RETURNING 1"
));

/// Sets the content reject flag of a node's open row, as
/// `write_prevalidated_embedding_outcomes` runs it.
pub(crate) const SET_EMBEDDING_REJECT_SQL: PerLayout = per_layout!(|w| concat!(
    "UPDATE nodes SET embedding_rejected = 1
                             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                               AND node_id = ?4 AND snapshot_start = ?5 AND ",
    w::open!(),
    "
                             RETURNING 1"
));

impl SqliteStorage {
    /// Validates and persists one scope's complete vector/reject fanout.
    ///
    /// Validation is two-phase inside one `IMMEDIATE` transaction: every exact
    /// node anchor and vector HEAD is read first; only after all siblings pass
    /// does any vector window or node flag change. Direct flag updates touch
    /// only `embedding_rejected`, so stale caller copies cannot clobber content,
    /// locator, enrichment, or veracity.
    ///
    /// # Errors
    /// [`SqliteError::CasDrift`] for duplicate ids, ineligible/non-committed
    /// targets, exact-anchor drift, corrupt duplicate HEADs, or a newer vector
    /// HEAD; [`SqliteError::EmbeddingNonFinite`] for a non-finite component;
    /// typed vector configuration/dimension/driver errors otherwise.
    async fn apply_embedding_outcomes(
        &self,
        scope: &Scope,
        writes: Vec<EmbeddingWrite>,
    ) -> Result<EmbeddingApplyReport, SqliteError> {
        self.apply_embedding_outcomes_admitting(scope, writes, None)
            .await
            .map(|report| report.expect("an unbounded batch is always admitted"))
    }

    async fn apply_embedding_outcomes_admitting(
        &self,
        scope: &Scope,
        writes: Vec<EmbeddingWrite>,
        deadline: Option<std::time::Instant>,
    ) -> Result<Option<EmbeddingApplyReport>, SqliteError> {
        if writes.is_empty() {
            return Ok(Some(EmbeddingApplyReport::default()));
        }

        let this = self.clone();
        let scope = scope.clone();
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                // Validation reads the schema, so it runs in the same operation.
                this.prevalidate_embedding_outcomes(conn, &writes)?;
                if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
                    return Ok(None);
                }
                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                // BEGIN IMMEDIATE may wait on another connection. Only the
                // actual write-lock holder can admit publication safely.
                if deadline.is_some_and(|end| std::time::Instant::now() >= end) {
                    return Ok(None);
                }
                let artifact = match &scope {
                    Scope::Artifact(artifact) => Some(artifact),
                    Scope::Corpus => None,
                };
                if let Some(artifact) = artifact {
                    reject_applied_checkpoint(&tx, artifact, "apply_embedding_outcomes")?;
                }
                let report = this.write_prevalidated_embedding_outcomes(&tx, &scope, &writes)?;
                if let Some(artifact) = artifact {
                    bump_mutation_epoch(&tx, artifact)?;
                }
                tx.commit()?;
                Ok(Some(report))
            })
            .await
    }

    /// Runs the complete zero-write batch/configuration validation shared by
    /// ordinary vector application and the combined ingest-candidate
    /// transaction.
    pub(crate) fn prevalidate_embedding_outcomes(
        &self,
        conn: &Connection,
        writes: &[EmbeddingWrite],
    ) -> Result<(), SqliteError> {
        if writes.is_empty() {
            return Ok(());
        }

        let dim = self.require_vector_ready(conn)?;
        let mut ids = BTreeSet::new();
        for write in writes {
            if !ids.insert((write.node_id.clone(), write.facet)) {
                return Err(SqliteError::CasDrift {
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
                return Err(SqliteError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::MalformedIntent,
                    detail: "an over-cap summary is split, never recorded as a reject".to_string(),
                });
            }
            if let EmbeddingOutcome::Embedded(embedding) = &write.outcome {
                if embedding.len() != dim {
                    return Err(SqliteError::EmbeddingDimensionMismatch {
                        expected: dim,
                        actual: embedding.len(),
                    });
                }
                if let Some((index, value)) = embedding
                    .iter()
                    .enumerate()
                    .find(|(_, value)| !value.is_finite())
                {
                    return Err(SqliteError::EmbeddingNonFinite {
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
    pub(crate) fn write_prevalidated_embedding_outcomes(
        &self,
        tx: &Connection,
        scope: &Scope,
        writes: &[EmbeddingWrite],
    ) -> Result<EmbeddingApplyReport, SqliteError> {
        let layout = self.layout();
        if writes.is_empty() {
            return Ok(EmbeddingApplyReport::default());
        }
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut vector_heads = Vec::with_capacity(writes.len());

        // PRE-FLIGHT every sibling before the first mutation.
        for write in writes {
            let mut stmt = tx.prepare(
                // Every raw-text column the fingerprint covers casts to BLOB
                // so it sees the bytes that were written: a tier-2 node's
                // `name` is its whole source expression and its `content` is
                // raw source, either of which may legally contain U+0000
                // (`crate::text`).
                EMBEDDING_TARGET_ROW_SQL.get(layout),
            )?;
            let mut rows = stmt.query((scope_kind, artifact_id, branch, write.node_id.as_str()))?;
            let Some(row) = rows.next()? else {
                return Err(SqliteError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::TargetAbsent,
                    detail: "embedding target has no open node row".to_string(),
                });
            };
            let snapshot_start: i64 = row.get(0)?;
            let locator = row
                .get::<_, Option<String>>(1)?
                .as_deref()
                .map(serde_json::from_str::<Locator>)
                .transpose()?;
            // `kind`/`name` are NOT NULL in the schema, so a NULL here is
            // corruption rather than an absent value.
            let kind = crate::text::blob_text(row, 2, "kind")?
                .ok_or_else(|| SqliteError::CorruptRow("node kind is NULL".to_string()))?;
            let name = crate::text::blob_text(row, 3, "name")?
                .ok_or_else(|| SqliteError::CorruptRow("node name is NULL".to_string()))?;
            let content = crate::text::blob_text(row, 4, "content")?;
            let enrichment_status: Option<String> = row.get(5)?;
            let summary_len: Option<i64> = row.get(6)?;
            if rows.next()?.is_some() {
                return Err(SqliteError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: "embedding target has multiple open node rows".to_string(),
                });
            }

            let open_snapshot = Snapshot::new(snapshot_start);
            if !is_embedding_committed_snapshot(open_snapshot) {
                return Err(SqliteError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: "embedding target is negative or a live working-band row".to_string(),
                });
            }
            if open_snapshot != write.expected_snapshot_start {
                return Err(SqliteError::CasDrift {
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
                return Err(SqliteError::CasDrift {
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
                        return Err(SqliteError::CasDrift {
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
                        return Err(SqliteError::CasDrift {
                            id: write.node_id.clone(),
                            cause: CasDriftCause::MalformedIntent,
                            detail: "summary embedding target has no accepted summary".to_string(),
                        });
                    }
                }
            }

            let mut vector_stmt = tx.prepare(OPEN_VECTOR_START_SQL.get(layout))?;
            let mut vector_rows = vector_stmt.query((
                scope_kind,
                artifact_id,
                branch,
                write.node_id.as_str(),
                write.facet.as_str(),
            ))?;
            let vector_head = match vector_rows.next()? {
                Some(row) => Some(row.get::<_, i64>(0)?),
                None => None,
            };
            if vector_rows.next()?.is_some() {
                return Err(SqliteError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: "embedding target has multiple open vector rows".to_string(),
                });
            }
            if vector_head
                .map(Snapshot::new)
                .is_some_and(|head| !is_embedding_committed_snapshot(head))
            {
                return Err(SqliteError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::CorruptHistory,
                    detail: "embedding target has a negative or working-band vector head"
                        .to_string(),
                });
            }
            if vector_head.is_some_and(|head| head > write.expected_snapshot_start.value()) {
                return Err(SqliteError::CasDrift {
                    id: write.node_id.clone(),
                    cause: CasDriftCause::AnchorDrift,
                    detail: "embedding target has a newer open vector row".to_string(),
                });
            }
            vector_heads.push(vector_head);
        }

        let coverage_present: bool = tx.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='work_embedding_coverage')",
            [], |row| row.get(0),
        )?;
        let mut report = EmbeddingApplyReport::default();
        for (write, vector_head) in writes.iter().zip(vector_heads) {
            // A same-window overwrite may change the model without changing the
            // vector UUID. Only the publishing transaction can certify its config.
            if coverage_present {
                tx.execute(
                    "DELETE FROM work_embedding_coverage WHERE artifact_id=? AND branch=? AND node_id=? AND facet=?",
                    (artifact_id, branch, write.node_id.as_str(), write.facet.as_str()),
                )?;
            }
            match &write.outcome {
                EmbeddingOutcome::Embedded(embedding) => {
                    let stored = embedding_bytes(embedding);
                    match vector_head {
                        Some(prior) if prior < write.expected_snapshot_start.value() => {
                            tx.execute(
                                crate::embedding_rows::CLOSE_OPEN_FACET_SQL.get(layout),
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    write.expected_snapshot_start.value(),
                                ),
                            )?;
                            tx.execute(
                                crate::embedding_rows::INSERT_OPEN_SQL,
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    stored.as_slice(),
                                    write.expected_snapshot_start.value(),
                                ),
                            )?;
                        }
                        Some(_) => {
                            tx.execute(
                                REWRITE_OPEN_VECTOR_SQL.get(layout),
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    stored.as_slice(),
                                ),
                            )?;
                        }
                        None => {
                            tx.execute(
                                crate::embedding_rows::INSERT_OPEN_SQL,
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    stored.as_slice(),
                                    write.expected_snapshot_start.value(),
                                ),
                            )?;
                        }
                    }
                    // The reject flag is the content facet's; a summary vector
                    // landing must not clear a content reject.
                    if write.facet == EmbeddingFacet::Content {
                        let changed = returned_rows(
                            tx,
                            CLEAR_EMBEDDING_REJECT_SQL.get(layout),
                            (
                                scope_kind,
                                artifact_id,
                                branch,
                                write.node_id.as_str(),
                                write.expected_snapshot_start.value(),
                            ),
                        )?;
                        if changed != 1 {
                            return Err(SqliteError::CasDrift {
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
                        Some(prior) if prior < write.expected_snapshot_start.value() => {
                            tx.execute(
                                crate::embedding_rows::CLOSE_OPEN_FACET_SQL.get(layout),
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    write.expected_snapshot_start.value(),
                                ),
                            )?;
                        }
                        Some(_) => {
                            tx.execute(
                                crate::embedding_rows::DELETE_OPEN_AT_START_SQL.get(layout),
                                (
                                    scope_kind,
                                    artifact_id,
                                    branch,
                                    write.node_id.as_str(),
                                    write.facet.as_str(),
                                    write.expected_snapshot_start.value(),
                                ),
                            )?;
                        }
                        None => {}
                    }
                    let changed = returned_rows(
                        tx,
                        SET_EMBEDDING_REJECT_SQL.get(layout),
                        (
                            scope_kind,
                            artifact_id,
                            branch,
                            write.node_id.as_str(),
                            write.expected_snapshot_start.value(),
                        ),
                    )?;
                    if changed != 1 {
                        return Err(SqliteError::CasDrift {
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
    ///   (`snapshot_end = snapshot`) and OPEN a fresh one — both rows stay
    ///   physically present, so a superseded vector is time-travellable, never
    ///   lost, and `top_k` (HEAD-only) returns just the new one.
    /// - Re-embed at the SAME `snapshot` as the open row ⇒ overwrite its
    ///   embedding IN PLACE (window unchanged). Embeddings are a DERIVED
    ///   side-index (like activation), so the latest vector wins at HEAD without
    ///   minting a spurious backward window; the equal-snapshot case is an
    ///   idempotent re-embed, not a history event.
    /// - Re-embed at a STRICTLY-EARLIER `snapshot` than the open row ⇒ a
    ///   forward-only REJECT ([`SqliteError::EmbeddingSnapshotNotForward`]):
    ///   the open row is NEWER, so an in-place overwrite would let a stale /
    ///   out-of-order writer CLOBBER the newer HEAD vector. Zero writes (the txn is
    ///   rolled back) — never a silent backward clobber.
    ///
    /// Runs the read + close + insert in ONE `Immediate` transaction so a
    /// concurrent reader never observes the closed-but-not-yet-reopened gap.
    ///
    /// # Errors
    /// Returns [`SqliteError::VectorNotConfigured`] if no width is set,
    /// [`SqliteError::VectorSchemaMissing`] if the width is configured but the
    /// index DDL never ran (configure-after-ensure),
    /// [`SqliteError::EmbeddingDimensionMismatch`] if `embedding.len() !=` the
    /// configured width, [`SqliteError::EmbeddingSnapshotNotForward`] if
    /// `snapshot` is strictly earlier than the identity's open embedding row
    /// (stale-writer clobber), or [`SqliteError::Backend`] on a driver
    /// failure.
    #[cfg(test)]
    pub(crate) async fn upsert_node_embedding(
        &self,
        scope: &Scope,
        node_id: &NodeId,
        snapshot: Snapshot,
        embedding: &[f32],
    ) -> Result<(), SqliteError> {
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
    ) -> Result<(), SqliteError> {
        let layout = self.layout();
        use hylla_test_support::rows::{EmbeddingRow, ScopeKey, Window};

        let this = self.clone();
        let (scope, node_id, embedding) = (scope.clone(), node_id.clone(), embedding.to_vec());
        let role = self.role;
        self.conn
            .with_conn(move |conn| {
                let (scope, node_id) = (&scope, &node_id);
                let facet = facet.as_str();
                let dim = this.require_vector_ready(conn)?;
                if embedding.len() != dim {
                    return Err(SqliteError::EmbeddingDimensionMismatch {
                        expected: dim,
                        actual: embedding.len(),
                    });
                }
                let (scope_kind, artifact_id, branch) = scope_columns(scope);
                let stored = embedding_bytes(&embedding);

                let (tx, _) = crate::schema::begin_checked_write(conn, role)?;
                let artifact = match scope {
                    Scope::Artifact(artifact) => Some(artifact),
                    Scope::Corpus => None,
                };
                if let Some(artifact) = artifact {
                    reject_applied_checkpoint(&tx, artifact, "upsert_node_embedding")?;
                }

                // AF8 coherence guard: the `(scope, node_id)` identity MUST exist in
                // `nodes` (ANY window) before an embedding is filed under it. An embedding
                // is a DERIVED side-index OF a node; a caller typo swapping ids/scopes
                // would otherwise file B's vector under A's scope, and a scoped `top_k(A)`
                // would surface a PHANTOM hit `get_node(A, B)` can never resolve. Checked
                // INSIDE this write txn so a concurrent node eviction cannot race the guard.
                // On reject the txn is dropped (rolled back) — ZERO writes.
                let node_exists = {
                    let mut stmt = tx.prepare(
                        "SELECT 1 FROM nodes
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                     LIMIT 1",
                    )?;
                    let mut rows =
                        stmt.query((scope_kind, artifact_id, branch, node_id.as_str()))?;
                    rows.next()?.is_some()
                };
                if !node_exists {
                    tx.rollback()?;
                    return Err(SqliteError::EmbeddingForUnknownNode {
                        scope: scope.clone(),
                        id: node_id.clone(),
                    });
                }

                // The identity's currently-open (HEAD) row's `snapshot_start`, if any.
                let open_start: Option<i64> = {
                    let mut stmt = tx.prepare(OPEN_FACET_START_SQL.get(layout))?;
                    let mut rows =
                        stmt.query((scope_kind, artifact_id, branch, node_id.as_str(), facet))?;
                    match rows.next()? {
                        Some(row) => Some(row.get(0)?),
                        None => None,
                    }
                };

                match open_start {
                    // Forward re-embed: close the prior open window AT `snapshot`, then
                    // open a fresh row — the prior embedding survives as history.
                    Some(prior) if prior < snapshot.value() => {
                        tx.execute(
                            CLOSE_OPEN_FACET_SQL.get(layout),
                            (
                                scope_kind,
                                artifact_id,
                                branch,
                                node_id.as_str(),
                                facet,
                                snapshot.value(),
                            ),
                        )?;
                        EmbeddingRow::new(
                            ScopeKey::raw(scope_kind, artifact_id, branch),
                            node_id.as_str(),
                            facet,
                            stored.as_slice(),
                            Window::open(snapshot.value()),
                        )
                        .insert(&tx)?;
                    }
                    // Idempotent re-embed at the SAME snapshot as the open row: overwrite
                    // its vector in place, keeping its window. The latest vector wins at
                    // HEAD without minting a spurious backward window.
                    Some(prior) if prior == snapshot.value() => {
                        tx.execute(
                            REWRITE_OPEN_FACET_SQL.get(layout),
                            (
                                scope_kind,
                                artifact_id,
                                branch,
                                node_id.as_str(),
                                facet,
                                stored.as_slice(),
                            ),
                        )?;
                    }
                    // Stale / out-of-order writer: the open row is at a STRICTLY
                    // LATER snapshot than this write, so overwriting it in place would
                    // clobber the newer HEAD vector. Forward-only reject — roll the txn
                    // back (zero writes) and surface both bands typed, never a silent
                    // backward clobber. (`prior < snapshot` and `prior == snapshot` are
                    // handled above, so this arm is exactly `prior > snapshot`.)
                    Some(prior) => {
                        tx.rollback()?;
                        return Err(SqliteError::EmbeddingSnapshotNotForward {
                            id: node_id.clone(),
                            open: prior,
                            attempted: snapshot.value(),
                        });
                    }
                    // First embedding for this identity: open a fresh row at `snapshot`.
                    None => {
                        EmbeddingRow::new(
                            ScopeKey::raw(scope_kind, artifact_id, branch),
                            node_id.as_str(),
                            facet,
                            stored.as_slice(),
                            Window::open(snapshot.value()),
                        )
                        .insert(&tx)?;
                    }
                }

                if let Some(artifact) = artifact {
                    bump_mutation_epoch(&tx, artifact)?;
                }
                tx.commit()?;
                Ok(())
            })
            .await
    }
}

/// Whether a node/vector head is committed for embedding-outcome purposes.
///
/// Legacy raw band-zero values `0..SCALE` remain committed content under
/// Snapshot's compatibility ruling even though their non-zero remainder
/// makes `Snapshot::is_committed` unsuitable here. Negative raw values are
/// corruption, and positive GDD working-band values are uncommitted.
fn is_embedding_committed_snapshot(snapshot: Snapshot) -> bool {
    snapshot.value() >= 0 && !crate::apply::is_gdd_working_band(snapshot)
}

/// The stored form of an embedding: each component's little-endian `f32`
/// bytes, in order, with no header — `4 * dim` bytes. A query vector is bound
/// in the same form, so the distance function reads both operands alike.
fn embedding_bytes(embedding: &[f32]) -> Vec<u8> {
    embedding
        .iter()
        .flat_map(|component| component.to_le_bytes())
        .collect()
}

/// The components of a vector stored as [`embedding_bytes`] writes it; `None`
/// when the bytes are not whole `f32` components.
fn embedding_from_bytes(bytes: &[u8]) -> Option<Vec<f32>> {
    let (components, rest) = bytes.as_chunks::<4>();
    rest.is_empty()
        .then(|| components.iter().map(|c| f32::from_le_bytes(*c)).collect())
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
/// [`SqliteError::CorruptRow`] naming the node, never an empty-kind hit.
/// `language` stays `None`: `nodes` stores none.
///
/// `score` = `1 - cos_distance` (cosine SIMILARITY), a strictly monotone
/// DECREASING transform of the row's distance (col 1): nearest (distance 0 ⇒
/// score 1) ranks highest, so `score` order and distance order AGREE — an
/// exact match scores best.
///
/// The distance is NULL when a vector is zero-MAGNITUDE (cosine is undefined
/// without a direction — a degenerate query or a stored all-zero embedding).
/// Such rows carry NO similarity signal, so they sort LAST (`NULLS LAST` in
/// the query) and score `0.0` (worst). They are still returned: dropping them
/// would return fewer than `k` from a scope that holds `k`.
///
/// Every hit states it is exact: the scan that produced it scored every open
/// row in scope.
fn embedding_row_to_hit(row: &Row<'_>) -> Result<SearchHit, SqliteError> {
    let node_id: String = row.get(0)?;
    let id = parse_node_id(&node_id)?;
    let distance: Option<f64> = row.get(1)?;
    let facet = parse_facet(&row.get::<_, String>(2)?)?;
    let (Some(kind), Some(name)) = (
        row.get::<_, Option<String>>(6)?,
        row.get::<_, Option<String>>(7)?,
    ) else {
        return Err(SqliteError::CorruptRow(format!(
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
        score: crate::distance::score_of(distance),
        veracity: crate::search::hit_veracity(veracity, &node_id)?,
        matched_facet: Some(facet),
        approximate: Some(false),
        match_tier: hylla_model::MatchTier::Blended,
        explored: None,
    })
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeIdBuilder};
    use hylla_test_support::rows::{
        EmbeddingRow, NodeRow, ScopeKey, Window, end_from_stored, open_sql,
    };
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::VectorIndexDeclaration;

    /// The vector reads take their open test from the window home and keep the
    /// text they had, so the statement cache sees the same text.
    #[test]
    fn the_open_vector_reads_keep_their_text() {
        let layout = crate::window::Layout::NullOpen;
        let cases = [
            (
                "open at",
                VECTOR_OPEN_AT_SQL.get(layout),
                "SELECT 1 FROM node_embeddings
     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
       AND snapshot_start <= ?5 AND (snapshot_end IS NULL OR snapshot_end > ?5)
     LIMIT 1",
            ),
            (
                "open start",
                OPEN_FACET_START_SQL.get(layout),
                "SELECT snapshot_start FROM node_embeddings
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND snapshot_end IS NULL",
            ),
            (
                "close",
                CLOSE_OPEN_FACET_SQL.get(layout),
                "UPDATE node_embeddings SET snapshot_end = ?6
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND snapshot_end IS NULL",
            ),
            (
                "rewrite",
                REWRITE_OPEN_FACET_SQL.get(layout),
                "UPDATE node_embeddings SET embedding = ?6
                     WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                       AND facet = ?5 AND snapshot_end IS NULL",
            ),
        ];
        for (name, generated, written) in cases {
            assert_eq!(generated, written, "{name}");
        }
    }

    /// The snapshot the generic vector tests stamp their embeddings at — a
    /// committed band (open at HEAD). WG6 stamps embeddings at snapshot bands;
    /// these HEAD-recall tests use ONE band, so the exact value is immaterial as
    /// long as the row stays `snapshot_end IS NULL`.
    fn s1() -> Snapshot {
        Snapshot::committed(1).expect("committed(1)")
    }

    /// The width the generic vector tests parameterize on. Not `8` by any
    /// contract — just a concrete configured value proving the width is a
    /// parameter (the multi-dim tests exercise `3` and `1536` explicitly).
    const TEST_DIM: usize = 8;

    /// A schema-ready store CONFIGURED at `dim` before schema creation — the
    /// activation order every real caller uses (configure → ensure).
    async fn store_with_dim(dim: usize) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(dim as u32).expect("dim > 0"))
            .expect("configure_embedding_dim");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
    }

    async fn store() -> SqliteStorage {
        store_with_dim(TEST_DIM).await
    }

    /// Seeds a minimal OPEN `nodes` row for `(scope, id)` so the AF8 existence
    /// guard in [`SqliteStorage::upsert_node_embedding`] is satisfied — an
    /// embedding may only be filed under a node the graph actually contains. Raw
    /// INSERT (a real stored row) of the smallest shape the guard reads (identity,
    /// the NOT NULL `kind`/`name`, an open window). Uses insert-or-ignore so
    /// re-seeding the same identity (re-embed tests) is a no-op.
    async fn seed_node(storage: &SqliteStorage, scope: &Scope, id: &NodeId) {
        let (sk, aid, br) = scope_columns(scope);
        storage
            .conn
            .execute(
                "INSERT OR IGNORE INTO nodes
                    (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start)
                 VALUES (?1, ?2, ?3, ?4, 'fn', 'thing', ?5)",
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

    /// The `embedding` column of a width-8 table, spelled out rather than
    /// rendered, so a test that builds a table by hand states the on-disk text
    /// and does not follow the renderer wherever it goes.
    const EMBEDDING_COLUMN_8: &str = "embedding BLOB NOT NULL \
         CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * 8)";

    /// `[1, 0, 0, 0, 0, 0, 0, 0]` and `[0, 1, 0, 0, 0, 0, 0, 0]` as stored.
    const AXIS_0_BLOB: &str = "X'0000803F00000000000000000000000000000000000000000000000000000000'";
    const AXIS_1_BLOB: &str = "X'000000000000803F000000000000000000000000000000000000000000000000'";

    /// The renderer writes exactly the column the hand-built tables state.
    #[test]
    fn the_embedding_column_is_a_blob_with_a_width_check() {
        assert_eq!(
            embedding_column_sql(NonZeroU32::new(8).expect("8")),
            EMBEDDING_COLUMN_8
        );
        assert_eq!(embedding_bytes(&axis(0)), blob_literal_bytes(AXIS_0_BLOB));
        assert_eq!(embedding_bytes(&axis(1)), blob_literal_bytes(AXIS_1_BLOB));
    }

    /// The bytes an `X'..'` literal denotes.
    fn blob_literal_bytes(literal: &str) -> Vec<u8> {
        let hex = literal
            .strip_prefix("X'")
            .and_then(|rest| rest.strip_suffix('\''))
            .expect("an X'..' literal");
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("hex"))
            .collect()
    }

    /// The table itself refuses a vector of any other width, and anything that
    /// is not a BLOB, whichever handle or tool writes the row.
    #[tokio::test]
    async fn the_table_refuses_a_vector_of_another_width_or_type() {
        let storage = store().await;
        let insert = |embedding: &'static str| {
            let storage = storage.clone();
            async move {
                storage
                    .conn
                    .execute(
                        &format!(
                            "INSERT INTO node_embeddings
                                (scope_kind, artifact_id, branch, node_id, facet, embedding,
                                 snapshot_start)
                             VALUES ('artifact', 'a', 'main', 'a@main/n', 'content',
                                     {embedding}, 1)"
                        ),
                        (),
                    )
                    .await
            }
        };
        for (what, embedding) in [
            ("one component short", "zeroblob(28)"),
            ("one component long", "zeroblob(36)"),
            ("one byte long", "zeroblob(33)"),
            ("empty", "zeroblob(0)"),
            // 32 characters: `length` alone would pass it.
            (
                "text of the right length",
                "'0123456789abcdef0123456789abcdef'",
            ),
        ] {
            let error = insert(embedding)
                .await
                .expect_err("the width CHECK refuses the row");
            let SqliteError::Backend(cause) = &error else {
                panic!("{what}: not a backend refusal: {error:?}");
            };
            // SQLITE_CONSTRAINT_CHECK = SQLITE_CONSTRAINT (19) | (1 << 8).
            assert_eq!(
                cause.code().map(|code| (code.primary, code.extended)),
                Some((19, 275)),
                "{what}: {error:?}"
            );
        }
        let mut rows = storage
            .conn
            .query("SELECT count(node_id) FROM node_embeddings", ())
            .await
            .expect("count");
        let stored: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(stored, 0, "a refused row was stored");

        // The control: the same statement with a vector of the configured
        // width is accepted, so the refusals above are the CHECK's.
        insert("zeroblob(32)")
            .await
            .expect("a width-8 vector is accepted");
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
    async fn ensure_vector_schema_repairs_an_orphan_and_records_a_corrupt_row() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/vector-schema-sweep", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let storage = store().await;
        let orphan = located_eligible_node(&artifact, "orphan", s1(), "src/orphan.rs");
        let corrupt = located_eligible_node(&artifact, "corrupt", s1(), "src/corrupt.rs");
        apply_nodes(
            &storage,
            scope.clone(),
            vec![orphan.clone(), corrupt.clone()],
        )
        .await;
        storage
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&orphan, 0), embedded_write(&corrupt, 1)],
            )
            .await
            .expect("seed vectors");
        let close = Snapshot::committed(2).expect("close");
        in_write_tx(&storage, Staged::Keep, {
            let (scope, orphan_id, corrupt_id) = (
                scope.clone(),
                orphan.core.id.clone(),
                corrupt.core.id.clone(),
            );
            move |tx| {
                close_node_raw(tx, &scope, &orphan_id, close.value());
                close_node_raw(tx, &scope, &corrupt_id, -1);
            }
        })
        .await;

        storage.ensure_vector_schema().await.expect("schema opens");
        assert_eq!(
            embedding_windows(&storage, &scope, &orphan.core.id).await,
            vec![(s1().value(), Some(close.value()))],
            "the public vector-schema route repairs the bounded orphan"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &corrupt.core.id).await,
            vec![(s1().value(), None)],
            "a refused corrupt row stays unchanged"
        );
        let warning = storage.embedding_sweep_warning().expect("typed warning");
        assert!(warning.failure.is_none(), "{warning:?}");
        assert_eq!(warning.refused.len(), 1, "{warning:?}");
        assert_eq!(warning.refused[0].node_id, corrupt.core.id.as_str());
        assert!(
            warning.refused[0].reason.contains("corrupt close -1"),
            "{warning:?}"
        );
    }

    #[tokio::test]
    async fn the_open_time_sweep_returns_a_real_writer_lock_instead_of_a_warning() {
        let layout = crate::window::Layout::NullOpen;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-open-lock", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("sweep-lock.sqlite3");
        let storage = SqliteStorage::open_local(&path).await.expect("open");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("schema");
        let left = located_eligible_node(&artifact, "left-behind", s1(), "src/left.rs");
        apply_nodes(&storage, scope.clone(), vec![left.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&left, 0)])
            .await
            .expect("seed the vector");
        let (store, file) = (&storage, &path);
        let sweep_under_a_held_lock = move || async move {
            let rival = Connection::open(file).expect("rival connection");
            rival
                .execute_batch("BEGIN IMMEDIATE")
                .expect("hold writer lock");
            let result = store
                .conn
                .with_conn(move |conn| {
                    conn.busy_timeout(std::time::Duration::ZERO)?;
                    embedding_sweep_at_open(conn, layout)
                })
                .await;
            rival
                .execute_batch("ROLLBACK")
                .expect("release writer lock");
            result
        };

        // Nothing to retire: the sweep only reads, so the held lock is no
        // obstacle.
        assert_eq!(
            sweep_under_a_held_lock()
                .await
                .expect("a sweep that only reads"),
            None
        );

        // An orphan an older build left: the sweep must write, so it meets
        // the lock and returns it for the open's retry.
        let c2 = Snapshot::committed(2).expect("c2");
        let (sk, aid, br) = scope_columns(&scope);
        let closed = storage
            .conn
            .execute_returning(
                &format!(
                    "UPDATE nodes SET snapshot_end = ?5
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND {open}
                 RETURNING 1",
                    open = open_sql("")
                ),
                (sk, aid, br, left.core.id.as_str(), c2.value()),
            )
            .await
            .expect("an older build's close");
        assert_eq!(closed, 1);
        let error = sweep_under_a_held_lock()
            .await
            .expect_err("a held writer must reach the open's retry route");
        assert!(
            matches!(error, SqliteError::WriteContentionUndeclared { .. }),
            "the connection reports the undeclared lock policy, not a data warning: {error:?}"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &left.core.id).await,
            vec![(s1().value(), None)],
            "the refused sweep changed nothing"
        );
        let restored = storage
            .conn
            .with_conn(move |conn| embedding_sweep_at_open(conn, layout))
            .await
            .expect("the same sweep succeeds after the rival releases");
        assert_eq!(restored, None);
        assert_eq!(
            embedding_windows(&storage, &scope, &left.core.id).await,
            vec![(s1().value(), Some(c2.value()))],
            "once free, the sweep retires the orphan"
        );
    }

    #[tokio::test]
    async fn promotion_checks_vectors_of_promoted_opens_and_deleted_residue() {
        for residue in [false, true] {
            let artifact = ArtifactRef::new("github.com/hylla-io/promote-changed-ids", "main")
                .expect("artifact");
            let scope = Scope::Artifact(artifact.clone());
            let storage = store().await;
            let working = Snapshot::working(1, 1).expect("working");
            let node = located_eligible_node(&artifact, "changed", working, "src/changed.rs");
            storage
                .seed_raw(hylla_model::ChangeSet {
                    scope: scope.clone(),
                    nodes: vec![node.clone()],
                    edges: vec![],
                    evict_file_paths: vec![],
                })
                .await
                .expect("seed working node");
            if residue {
                in_write_tx(&storage, Staged::Keep, {
                    let (scope, id) = (scope.clone(), node.core.id.clone());
                    move |tx| {
                        close_node_raw(
                            tx,
                            &scope,
                            &id,
                            Snapshot::working(1, 2).expect("working close").value(),
                        )
                    }
                })
                .await;
            }
            insert_raw_vector_head(&storage, &scope, &node.core.id, s1().value()).await;
            let request = hylla_storage::PromoteWorking {
                artifact: artifact.clone(),
                band: 1,
                version: None,
                label: None,
                git_hash: Some("deadbeef".into()),
            };
            let error = storage
                .promote_working(request.clone())
                .await
                .expect_err("every changed identity must reject an unbounded vector");
            assert!(
                matches!(error, SqliteError::CasDrift { .. }),
                "residue={residue}: {error:?}"
            );
            assert_eq!(
                embedding_windows(&storage, &scope, &node.core.id).await,
                vec![(s1().value(), None)],
                "refusal preserves the vector"
            );
            let (sk, aid, br) = scope_columns(&scope);
            storage.conn.execute(
                "DELETE FROM node_embeddings WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND node_id=?4",
                (sk, aid, br, node.core.id.as_str()),
            ).await.expect("remove only the fixture's corrupt vector");
            let report = storage
                .promote_working(request)
                .await
                .expect("sound promotion control");
            assert_eq!(report.rows_promoted, u64::from(!residue));
            assert_eq!(report.residue_deleted, u64::from(residue));
        }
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

    /// `ANALYZE` + `PRAGMA optimize` populate `sqlite_stat1`, which changes the
    /// plans the planner picks. Whatever it picks, a populated table still
    /// answers: hits MUST come back.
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
        assert_eq!(hits.len(), 1, "post-ANALYZE top_k returned nothing");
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
    async fn vectorless_node_count_tracks_scoped_and_unscoped_reads() {
        let storage = store().await;
        let artifact = ArtifactRef::new("fixture", "main").unwrap();
        let other = ArtifactRef::new("fixture", "pending").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let pending = Scope::Artifact(other.clone());
        let id = NodeIdBuilder::new(&artifact).segment("item").build();
        let other_id = NodeIdBuilder::new(&other).segment("item").build();
        seed_node(&storage, &scope, &id).await;
        seed_node(&storage, &pending, &other_id).await;
        assert_eq!(storage.vectorless_node_count(None).await.unwrap(), Some(2));
        storage
            .upsert_node_embedding(&scope, &id, s1(), &[1.0; TEST_DIM])
            .await
            .unwrap();
        for (filter, expected) in [
            (None, None),
            (Some(&scope), None),
            (Some(&pending), Some(1)),
        ] {
            assert_eq!(
                storage.vectorless_node_count(filter).await.unwrap(),
                expected
            );
        }
    }

    #[tokio::test]
    async fn large_scope_vectorless_count_plan_and_timing() {
        let storage = store().await;
        let artifact = ArtifactRef::new("fixture", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let nodes: Vec<_> = (0..4096)
            .map(|i| eligible_node(&artifact, &format!("item{i}"), s1()))
            .collect();
        let first = nodes[0].core.id.clone();
        apply_nodes(&storage, scope.clone(), nodes).await;
        let sql = vectorless_count_sql(true, storage.layout());
        let plan_scope = scope.clone();
        let plan = storage
            .conn
            .with_read(move |conn| {
                let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?;
                let details = stmt
                    .query_map(scope_columns(&plan_scope), |r| r.get::<_, String>(3))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(details)
            })
            .await
            .unwrap();
        eprintln!("scoped count plan: {plan:?}");
        for expected in [Some(4096), None] {
            if expected.is_none() {
                storage
                    .upsert_node_embedding(&scope, &first, s1(), &[1.0; TEST_DIM])
                    .await
                    .unwrap();
            }
            let mut times = Vec::new();
            for _ in 0..21 {
                let start = std::time::Instant::now();
                let got = storage.vectorless_node_count(Some(&scope)).await.unwrap();
                times.push(start.elapsed());
                assert_eq!(got, expected);
            }
            times.sort_unstable();
            eprintln!(
                "4096 nodes, count={expected:?}, median of 21: {:?}",
                times[10]
            );
        }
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

    /// A scope with fewer true candidates than `k`, sharing the table with a
    /// much larger, CLOSER-to-the-query decoy scope. A search that took the
    /// nearest `k` of the whole table and filtered by scope afterwards would
    /// spend its `k` on the decoys and return far fewer than the true
    /// in-scope nearest-k with no error or flag. The scope filter must run
    /// before the limit: every true in-scope candidate is recalled however
    /// many closer out-of-scope rows exist.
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

    /// The search is exact at a `k` in the hundreds: it returns the true
    /// top-`k`. Row `rank` sits at angle `rank * STEP` from the query, so cosine
    /// distance rises strictly with `rank` and the brute-force answer is known
    /// by construction; rows go in permuted so rowid order is not the answer.
    #[tokio::test]
    async fn exact_vector_search_returns_the_true_top_k() {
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

    /// How many open rows `node_embeddings` holds, counted on a named column.
    async fn open_vector_rows(storage: &SqliteStorage) -> usize {
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT count(node_id) FROM node_embeddings WHERE {open}",
                    open = open_sql("")
                ),
                (),
            )
            .await
            .expect("count open vectors");
        let count: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        usize::try_from(count).expect("a count is not negative")
    }

    /// A `k` above the row count returns EVERY row, in brute-force order: the
    /// search has no cap of its own below what the corpus holds.
    #[tokio::test]
    async fn a_k_above_the_row_count_returns_every_row() {
        let storage = store().await;
        let (query, brute_force) = seed_ranked_arc(&storage).await;
        assert_eq!(open_vector_rows(&storage).await, ARC_ROWS);

        let hits = storage
            .top_k(
                &query,
                NonZeroU32::new(10 * ARC_ROWS as u32).expect("k > 0"),
                None,
            )
            .await
            .expect("top_k");
        assert_eq!(hits.len(), ARC_ROWS, "every stored vector is returned");
        let got: Vec<NodeId> = hits.iter().map(|h| h.id.clone()).collect();
        assert_eq!(got[..ARC_K], brute_force[..], "nearest first");
        let distinct: BTreeSet<&NodeId> = got.iter().collect();
        assert_eq!(distinct.len(), ARC_ROWS, "no row is returned twice");
        assert!(
            hits.windows(2).all(|pair| pair[0].score >= pair[1].score),
            "scores must not rise down the list"
        );
    }

    /// A vector with no direction has no distance. It still counts toward
    /// `k`: it is returned last with the worst score, never dropped, and a
    /// node holding two facets is returned once.
    #[tokio::test]
    async fn a_zero_magnitude_vector_is_returned_last_and_never_dropped() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-zero", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = |segment: &str| NodeIdBuilder::new(&artifact).segment(segment).build();
        let (near, far, zero) = (id("near"), id("far"), id("zero"));
        for node in [&near, &far, &zero] {
            seed_node(&storage, &scope, node).await;
        }
        let embed = |node: &NodeId, facet, vector: Vec<f32>| {
            let (storage, scope, node) = (storage.clone(), scope.clone(), node.clone());
            async move {
                storage
                    .upsert_node_embedding_facet(&scope, &node, facet, s1(), &vector)
                    .await
                    .expect("upsert");
            }
        };
        embed(&near, EmbeddingFacet::Content, axis(0)).await;
        embed(&near, EmbeddingFacet::Summary, axis(1)).await;
        embed(&far, EmbeddingFacet::Content, axis(1)).await;
        embed(&zero, EmbeddingFacet::Content, vec![0.0; TEST_DIM]).await;
        assert_eq!(open_vector_rows(&storage).await, 4);

        let hits = storage
            .top_k(&axis(0), NonZeroU32::new(64).expect("k"), Some(&scope))
            .await
            .expect("top_k");
        let got: Vec<(NodeId, f32)> = hits.iter().map(|h| (h.id.clone(), h.score)).collect();
        assert_eq!(got, vec![(near, 1.0), (far, 0.0), (zero.clone(), 0.0)]);

        // A limit that cuts the list cuts the directionless vector first.
        let hits = storage
            .top_k(&axis(0), NonZeroU32::new(2).expect("k"), Some(&scope))
            .await
            .expect("top_k");
        assert!(hits.iter().all(|h| h.id != zero), "{hits:?}");
        assert_eq!(hits.len(), 2);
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

    /// Everything a refused request could have changed: the rows this
    /// connection has written since it opened, the whole schema, and the open
    /// vector rows.
    async fn store_state(storage: &SqliteStorage) -> (u64, Vec<String>, usize) {
        let (changes, schema) = storage
            .conn
            .with_conn(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT type || ' ' || name || ' ' || coalesce(sql, '')
                       FROM sqlite_master ORDER BY type, name",
                )?;
                let schema = stmt
                    .query_map((), |row| row.get::<_, String>(0))?
                    .collect::<Result<Vec<_>, _>>()?;
                Ok((conn.total_changes(), schema))
            })
            .await
            .expect("read store state");
        (changes, schema, open_vector_rows(storage).await)
    }

    fn ann_params() -> hylla_model::AnnIndexParams {
        let n = |v: u32| NonZeroU32::new(v).expect("> 0");
        hylla_model::AnnIndexParams::new(
            n(200),
            n(70),
            n(24),
            1.2,
            hylla_model::NeighborCompression::Float32,
        )
        .expect("valid index parameters")
    }

    /// An approximate QUERY is refused by type before anything is read or
    /// written, never answered by the exact scan standing in for it.
    #[tokio::test]
    async fn an_approximate_search_is_refused_by_type_and_changes_nothing() {
        let storage = store().await;
        let (query, brute_force) = seed_ranked_arc(&storage).await;
        let k = NonZeroU32::new(5).expect("k > 0");
        let before = store_state(&storage).await;

        let err = storage
            .top_k_in(&query, k, None, approximate(ARC_ROWS))
            .await
            .expect_err("approximate search has no answer here");
        let StorageError::Backend(cause) = err else {
            panic!("expected a backend-wrapped cause, got {err:?}");
        };
        assert!(
            matches!(
                cause.downcast_ref::<SqliteError>(),
                Some(SqliteError::ApproximateSearchUnavailable)
            ),
            "got {cause:?}"
        );
        assert_eq!(store_state(&storage).await, before, "a refusal wrote");

        // The control: the same query in the exact mode answers on the same
        // store, so the refusal is the mode's and not a broken store's.
        let exact = storage
            .top_k_in(&query, k, None, VectorSearchMode::Exact)
            .await
            .expect("exact search answers");
        let got: Vec<NodeId> = exact.into_iter().map(|h| h.id).collect();
        assert_eq!(got[..], brute_force[..5]);
    }

    /// An approximate DECLARATION is refused by type before the connection is
    /// touched, on a fresh store and on one that already holds vectors; the
    /// store then still opens and searches exact.
    #[tokio::test]
    async fn an_approximate_declaration_is_refused_by_type_and_changes_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("corpus.db");
        let open = || {
            let path = path.clone();
            async move {
                let storage = SqliteStorage::open_local(&path).await.expect("open");
                storage
                    .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("> 0"))
                    .expect("dim");
                storage
            }
        };

        let fresh = open().await;
        let err = fresh
            .configure_vector_index(VectorIndexDeclaration::Approximate(ann_params()))
            .expect_err("an approximate index cannot be declared");
        assert!(
            matches!(err, SqliteError::ApproximateSearchUnavailable),
            "{err:?}"
        );
        let mut rows = fresh
            .conn
            .query("SELECT count(name) FROM sqlite_master", ())
            .await
            .expect("schema");
        let objects: i64 = rows.next().await.unwrap().unwrap().get(0).unwrap();
        assert_eq!(objects, 0, "a refused declaration created schema");

        fresh
            .configure_vector_index(VectorIndexDeclaration::Exact)
            .expect("the exact declaration is accepted");
        fresh.ensure_schema().await.expect("ensure_schema");
        let (query, brute_force) = seed_ranked_arc(&fresh).await;
        let before = store_state(&fresh).await;
        drop(fresh);

        let reopened = open().await;
        let err = reopened
            .configure_vector_index(VectorIndexDeclaration::Approximate(ann_params()))
            .expect_err("nor on a corpus that holds vectors");
        assert!(
            matches!(err, SqliteError::ApproximateSearchUnavailable),
            "{err:?}"
        );
        assert_eq!(
            store_state(&reopened).await,
            (0, before.1, before.2),
            "a refused declaration wrote rows or moved the schema"
        );
        reopened.ensure_schema().await.expect("ensure_schema");
        let hits = reopened
            .top_k(&query, NonZeroU32::new(10).expect("k"), None)
            .await
            .expect("exact search");
        let got: Vec<NodeId> = hits.into_iter().map(|h| h.id).collect();
        assert_eq!(got[..], brute_force[..10]);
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
    async fn seed_ranked_arc(storage: &SqliteStorage) -> ([f32; TEST_DIM], Vec<NodeId>) {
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
    /// the sibling test) creates the table at that width and round-trips a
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

        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        let k = NonZeroU32::new(1).unwrap();
        let err = storage.top_k(&[0.0_f32; 4], k, None).await.unwrap_err();
        assert!(matches!(err, StorageError::Backend(_)));
    }

    /// Acceptance (d): opening a database whose EXISTING `node_embeddings` table
    /// was built for a DIFFERENT width than this store is configured for fails
    /// LOUD on schema ensure (never a silent re-create / mixed-dimension index).
    #[tokio::test]
    async fn preexisting_table_of_wrong_width_fails_loud_on_ensure() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // A real `node_embeddings` table built at width 8 (as a prior open at a
        // different configured width would have left it).
        storage
            .conn
            .execute_batch(&vector_schema_sql(NonZeroU32::new(8).unwrap()))
            .await
            .expect("seed a width-8 node_embeddings table");
        crate::schema::stamp_seeded_shape_current(&storage).await;
        // Now configure a DIFFERENT width and ensure — must reject.
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                err,
                SqliteError::VectorDimMismatch {
                    existing: 8,
                    configured: 3
                }
            ),
            "wrong pre-existing width must fail loud, got {err:?}"
        );
    }

    /// Reconfiguring to a DIFFERENT width is a loud reject (the width is
    /// fixed once set); the SAME width is idempotent `Ok`.
    #[tokio::test]
    async fn reconfigure_to_a_different_width_fails_loud() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
            SqliteError::VectorDimReconfigured {
                existing: 8,
                requested: 16
            }
        ));
    }

    /// `parse_embedding_dim` reads the width out of the rendered column, at
    /// any width, and out of the whole rendered table.
    #[test]
    fn parse_embedding_dim_reads_the_width() {
        assert_eq!(
            parse_embedding_dim(&format!("CREATE TABLE t ({EMBEDDING_COLUMN_8})")),
            Some(8)
        );
        for dim in [1_u32, 3, 1536, 4096] {
            let dim = NonZeroU32::new(dim).expect("dim");
            assert_eq!(
                parse_embedding_dim(&vector_schema_sql(dim)),
                Some(dim.get() as usize)
            );
        }
        assert_eq!(parse_embedding_dim("CREATE TABLE t (x INTEGER)"), None);
    }

    /// SQL keywords are case-insensitive and whitespace between tokens is
    /// free: a table written in another case or layout MUST still give its
    /// width, or the mixed-width check would refuse a well-formed table.
    #[test]
    fn parse_embedding_dim_ignores_case_and_layout() {
        assert_eq!(
            parse_embedding_dim(
                "create table t (embedding blob not null \
                 check (typeof(embedding) = 'blob' and length(embedding) = 4 * 16))"
            ),
            Some(16)
        );
        assert_eq!(
            parse_embedding_dim(
                "CREATE TABLE t (\n\tembedding  BLOB\n\tNOT NULL\n\tCHECK(typeof(embedding)='blob' \
                 AND length(embedding)=4*768)\n)"
            ),
            Some(768)
        );
    }

    /// The parse targets the `embedding` COLUMN, not the first width CHECK
    /// anywhere. A drifted table with an AUXILIARY width-8 vector column
    /// BEFORE a width-16 `embedding` must report `16`, never the aux `8`
    /// (which would let a store configured at 8 pass over width-16 vectors).
    #[test]
    fn parse_embedding_dim_targets_the_embedding_column_not_the_first_width_check() {
        for aux in ["aux", "aux_embedding", "embedding_aux"] {
            let ddl = format!(
                "CREATE TABLE node_embeddings (
                     {aux} BLOB NOT NULL CHECK (typeof({aux}) = 'blob' AND length({aux}) = 4 * 8),
                     embedding BLOB NOT NULL
                         CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * 16))"
            );
            assert_eq!(parse_embedding_dim(&ddl), Some(16), "{aux}");
        }
        // A column that merely ends in `embedding`, checked against the real
        // column's name, is still not the `embedding` column.
        assert_eq!(
            parse_embedding_dim(
                "CREATE TABLE node_embeddings (aux_embedding BLOB NOT NULL \
                 CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * 8))"
            ),
            None
        );
    }

    /// The `_EMBEDDINGS` substring of the TABLE name `node_embeddings` is not
    /// the column.
    #[test]
    fn parse_embedding_dim_ignores_the_table_name_substring() {
        assert_eq!(
            parse_embedding_dim(&format!(
                "CREATE TABLE node_embeddings (id TEXT, {})",
                embedding_column_sql(NonZeroU32::new(32).expect("32"))
            )),
            Some(32)
        );
    }

    /// An `embedding` column that IS present but does not carry this adapter's
    /// type and width CHECK returns `None` — so the caller fails loud
    /// (present-but-unparseable), never silently treats it as absent or reads
    /// a width nothing enforces.
    #[test]
    fn parse_embedding_dim_none_when_the_embedding_column_enforces_no_width() {
        for (why, column) in [
            ("no CHECK at all", "embedding BLOB NOT NULL"),
            (
                "a width that is not a number",
                "embedding BLOB NOT NULL \
                 CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * nope)",
            ),
            (
                "no width at all",
                "embedding BLOB NOT NULL \
                 CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * )",
            ),
            (
                "a width with more arithmetic after it",
                "embedding BLOB NOT NULL \
                 CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * 8 + 4)",
            ),
            (
                "a length CHECK with no type CHECK",
                "embedding BLOB NOT NULL CHECK (length(embedding) = 4 * 8)",
            ),
            (
                "a typed vector column another engine defines",
                "embedding SOME_VECTOR(8) NOT NULL",
            ),
            (
                "a nullable column",
                "embedding BLOB CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * 8)",
            ),
        ] {
            assert_eq!(
                parse_embedding_dim(&format!("CREATE TABLE node_embeddings ({column})")),
                None,
                "{why}"
            );
        }
    }

    /// Acceptance (d) end-to-end with a LOWERCASE seed DDL: a pre-existing
    /// `node_embeddings` written in lowercase at width 8 and a store configured
    /// at a DIFFERENT width still fails LOUD on ensure, naming both widths.
    #[tokio::test]
    async fn lowercase_preexisting_table_of_wrong_width_fails_loud_on_ensure() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE IF NOT EXISTS node_embeddings (
                     scope_kind TEXT NOT NULL,
                     artifact_id TEXT NOT NULL,
                     branch TEXT NOT NULL,
                     node_id TEXT NOT NULL,
                     embedding blob not null
                         check (typeof(embedding) = 'blob' and length(embedding) = 4 * 8),
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id)
                 );",
            )
            .await
            .expect("seed a lowercase width-8 node_embeddings table");
        crate::schema::stamp_seeded_shape_current(&storage).await;
        storage
            .configure_embedding_dim(NonZeroU32::new(3).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                err,
                SqliteError::VectorDimMismatch {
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
    /// [`SqliteError::VectorSchemaMissing`] — never the engine's opaque "no
    /// such table" wrapped in an untyped `Backend`.
    #[tokio::test]
    async fn configure_after_ensure_top_k_fails_typed_vector_schema_missing() {
        use hylla_storage::Storage;

        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let cause = src
            .downcast_ref::<SqliteError>()
            .expect("Backend source downcasts to SqliteError");
        assert!(
            matches!(cause, SqliteError::VectorSchemaMissing),
            "configure-after-ensure top_k must fail typed VectorSchemaMissing, got {cause:?}"
        );
    }

    /// Item-3 footgun lock, write leg: `upsert_node_embedding` on a
    /// configure-after-ensure store fails with the TYPED
    /// [`SqliteError::VectorSchemaMissing`] (it returns `SqliteError` directly,
    /// so the variant is observed without a downcast).
    #[tokio::test]
    async fn configure_after_ensure_upsert_fails_typed_vector_schema_missing() {
        use hylla_storage::Storage;

        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
            matches!(err, SqliteError::VectorSchemaMissing),
            "configure-after-ensure upsert must fail typed VectorSchemaMissing, got {err:?}"
        );
    }

    /// Item-4 downcast lock: `top_k`'s dimension-mismatch reject maps to an
    /// opaque [`StorageError::Backend`], but its TYPED cause must survive —
    /// downcast the `Backend` source to [`SqliteError::EmbeddingDimensionMismatch`]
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
        let cause = src
            .downcast_ref::<SqliteError>()
            .expect("Backend source downcasts to SqliteError");
        assert!(
            matches!(
                cause,
                SqliteError::EmbeddingDimensionMismatch {
                    expected,
                    actual,
                } if *expected == TEST_DIM && *actual == TEST_DIM + 2
            ),
            "expected must equal the configured width and actual the supplied len, got {cause:?}"
        );
    }

    /// Item-4 downcast lock, write leg: `upsert_node_embedding` returns
    /// `SqliteError` directly, so its dimension-mismatch cause is observed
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
                SqliteError::EmbeddingDimensionMismatch {
                    expected,
                    actual,
                } if expected == TEST_DIM && actual == TEST_DIM + 3
            ),
            "upsert mismatch must carry the configured expected width, got {err:?}"
        );
    }

    /// S3 end-to-end: a pre-existing `node_embeddings` with an AUXILIARY width-8
    /// vector column ahead of a width-16 `embedding` column, opened by a store
    /// configured at 8. A first-width-anywhere parser would read the aux `8`,
    /// MATCH the configured width, and silently reuse the width-16 table
    /// (mixed-dimension corruption). The column-scoped parse must instead
    /// compare the real `embedding` width (16) and fail LOUD.
    #[tokio::test]
    async fn preexisting_aux_column_before_embedding_uses_embedding_width_on_ensure() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE node_embeddings (
                     aux BLOB NOT NULL CHECK (typeof(aux) = 'blob' AND length(aux) = 4 * 8),
                     scope_kind TEXT NOT NULL,
                     artifact_id TEXT NOT NULL,
                     branch TEXT NOT NULL,
                     node_id TEXT NOT NULL,
                     embedding BLOB NOT NULL
                         CHECK (typeof(embedding) = 'blob' AND length(embedding) = 4 * 16),
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id)
                 );",
            )
            .await
            .expect("seed a drifted aux-column-first table");
        crate::schema::stamp_seeded_shape_current(&storage).await;
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                err,
                SqliteError::VectorDimMismatch {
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
    /// [`SqliteError::VectorSchemaUnparseable`], never be treated as absent.
    #[tokio::test]
    async fn preexisting_table_with_unparseable_embedding_width_fails_loud_not_absent() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE node_embeddings (node_id TEXT PRIMARY KEY, embedding BLOB NOT NULL);",
            )
            .await
            .expect("seed a present-but-unparseable table");
        crate::schema::stamp_seeded_shape_current(&storage).await;
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(err, SqliteError::VectorSchemaUnparseable { .. }),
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
        let a = SqliteStorage::open_local(&path).await.expect("open a");
        let b = SqliteStorage::open_local(&path).await.expect("open b");
        a.configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure a @ 8");
        b.configure_embedding_dim(NonZeroU32::new(16).unwrap())
            .expect("configure b @ 16");

        // Both handles run their pre-check and observe the table ABSENT.
        assert!(
            a.conn
                .with_conn(|conn| SqliteStorage::existing_embedding_dim(conn))
                .await
                .expect("a pre-check")
                .is_none(),
            "a observes absent"
        );
        assert!(
            b.conn
                .with_conn(|conn| SqliteStorage::existing_embedding_dim(conn))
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
        let err = b
            .conn
            .with_conn(|conn| SqliteStorage::verify_on_disk_width(conn, 16))
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                SqliteError::VectorDimMismatch {
                    existing: 8,
                    configured: 16
                }
            ),
            "the create-race loser must fail loud on the re-check, got {err:?}"
        );

        // The winner's own re-check passes — exactly one width survives.
        a.conn
            .with_conn(|conn| SqliteStorage::verify_on_disk_width(conn, 8))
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
        let a = SqliteStorage::open_local(&path).await.expect("open a");
        let b = SqliteStorage::open_local(&path).await.expect("open b");
        a.configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure a @ 8");
        b.configure_embedding_dim(NonZeroU32::new(16).unwrap())
            .expect("configure b @ 16");

        a.ensure_schema().await.expect("a initializes the file @ 8");
        let err = b.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                err,
                SqliteError::VectorDimMismatch {
                    existing: 8,
                    configured: 16
                }
            ),
            "a second ensure at a different width must fail loud, got {err:?}"
        );
    }

    /// Reads the raw `(snapshot_start, snapshot_end)` rows for one identity,
    /// ordered by `snapshot_start` — the WG6 window surface the time-travel test
    /// asserts on (the port `top_k`/`get_node` only expose HEAD).
    async fn embedding_windows(
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
    ) -> Vec<(i64, Option<i64>)> {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                 ORDER BY snapshot_start",
                (scope_kind, artifact_id, branch, id.as_str()),
            )
            .await
            .expect("window query");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push((
                row.get(0).expect("start"),
                end_from_stored(row.get(1).expect("end")),
            ));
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
        // v2 is named by an embedding window alone, and is dated all the same.
        crate::snapshot_time::assert_every_window_is_dated(&storage).await;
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

    /// RIDER acceptance (i): a re-embed at a STRICTLY-EARLIER snapshot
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
                SqliteError::EmbeddingSnapshotNotForward { id: ref eid, open, attempted }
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // Pre-WG6 shape: identity-only PK, NO version columns.
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, {EMBEDDING_COLUMN_8},
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id));"
            ))
            .await
            .expect("seed pre-wg6 table");
        crate::schema::stamp_seeded_shape_current(&storage).await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-migrate", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("legacy").build();
        let (sk, aid, br) = scope_columns(&scope);
        storage
            .conn
            .execute(
                "INSERT INTO node_embeddings (scope_kind, artifact_id, branch, node_id, embedding)
                 VALUES (?1, ?2, ?3, ?4, X'0000803F00000000000000000000000000000000000000000000000000000000')",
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
    /// [`SqliteError::VectorMigrationBackfillConflict`], never a silent
    /// last-writer-wins drop.
    #[tokio::test]
    async fn migration_fails_loud_on_impossible_backfill_duplicate_identities() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // Drifted/foreign shape: NO PK, so duplicate identities are possible.
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, {EMBEDDING_COLUMN_8});"
            ))
            .await
            .expect("seed a drifted no-PK table");
        crate::schema::stamp_seeded_shape_current(&storage).await;
        // Two rows for the SAME identity — the impossible-backfill collision.
        for blob in [AXIS_0_BLOB, AXIS_1_BLOB] {
            storage
                .conn
                .execute(
                    &format!(
                        "INSERT INTO node_embeddings VALUES ('artifact','a','main','n1', {blob})"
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
                SqliteError::VectorMigrationBackfillConflict { duplicates } if duplicates == 1
            ),
            "duplicate-identity migration must fail loud, got {err:?}"
        );
    }

    /// V1 unit: `classify_wg6` reads the FULL WG6 shape, not just `snapshot_start`
    /// presence. A table with `snapshot_start` but no `snapshot_end`, or with
    /// `snapshot_start` OUTSIDE the PK, is `Partial` (named), never `Versioned`.
    #[test]
    fn classify_wg6_flags_partial_shapes_by_full_shape() {
        assert_eq!(classify_wg6(&[]), Wg6Shape::Absent);
        // Clean pre-WG6: identity-only PK, no version columns.
        assert_eq!(
            classify_wg6(&[("node_id".into(), 4), ("embedding".into(), 0),]),
            Wg6Shape::PreWg6
        );
        // Full WG6: snapshot_start in PK + snapshot_end present.
        assert_eq!(
            classify_wg6(&[
                ("node_id".into(), 4),
                ("snapshot_start".into(), 5),
                ("snapshot_end".into(), 0),
            ]),
            Wg6Shape::Versioned
        );
        // Partial: snapshot_start present but snapshot_end missing.
        assert_eq!(
            classify_wg6(&[("snapshot_start".into(), 5)]),
            Wg6Shape::Partial {
                missing: "snapshot_end column".into()
            }
        );
        // Partial: both columns present but snapshot_start NOT in the PK.
        assert_eq!(
            classify_wg6(&[("snapshot_start".into(), 0), ("snapshot_end".into(), 0),]),
            Wg6Shape::Partial {
                missing: "snapshot_start in PRIMARY KEY".into()
            }
        );
    }

    /// V1 end-to-end: a PARTIAL WG6 `node_embeddings` (carries `snapshot_start` but
    /// NO `snapshot_end`) is REJECTED LOUD on `ensure_vector_schema` — the old
    /// `snapshot_start`-only completeness probe accepted it, then `top_k` / the
    /// superseding upsert referenced the absent `snapshot_end` and failed at
    /// RUNTIME. The full-shape probe fails typed BEFORE any such op, naming the
    /// missing piece.
    #[tokio::test]
    async fn partial_wg6_table_missing_version_end_fails_loud_on_ensure() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // snapshot_start IN the PK, but NO snapshot_end column — a drifted/partial
        // migration.
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, {EMBEDDING_COLUMN_8},
                     snapshot_start INTEGER NOT NULL,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start));"
            ))
            .await
            .expect("seed a partial WG6 table (no snapshot_end)");
        crate::schema::stamp_seeded_shape_current(&storage).await;
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                &err,
                SqliteError::VectorSchemaPartialWg6 { missing } if missing.contains("snapshot_end")
            ),
            "partial WG6 (missing snapshot_end) must fail loud naming it, got {err:?}"
        );
    }

    /// V1 end-to-end: `snapshot_start` present as a plain column but OUTSIDE the
    /// PK is ALSO partial — a re-embed would clobber history (the PK can't hold a
    /// second row per identity). Rejected loud, never accepted as versioned.
    #[tokio::test]
    async fn version_start_outside_pk_fails_loud_on_ensure() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, {EMBEDDING_COLUMN_8},
                     snapshot_start INTEGER NOT NULL, snapshot_end INTEGER,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id));"
            ))
            .await
            .expect("seed snapshot_start-outside-PK table");
        crate::schema::stamp_seeded_shape_current(&storage).await;
        storage
            .configure_embedding_dim(NonZeroU32::new(8).unwrap())
            .expect("configure");
        let err = storage.ensure_vector_schema().await.unwrap_err();
        assert!(
            matches!(
                &err,
                SqliteError::VectorSchemaPartialWg6 { missing } if missing.contains("PRIMARY KEY")
            ),
            "snapshot_start outside the PK must fail loud, got {err:?}"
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
        let a = SqliteStorage::open_local(&path).await.expect("open a");
        let b = SqliteStorage::open_local(&path).await.expect("open b");
        // Full base schema (nodes table needed for the AF8 upsert guard).
        a.ensure_schema().await.expect("a base schema");
        // Replace the (vector-less) state with a PRE-WG6 node_embeddings table +
        // one legacy embedding row.
        a.conn
            .execute_batch(&format!(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                     node_id TEXT NOT NULL, {EMBEDDING_COLUMN_8},
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id));"
            ))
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
                 VALUES (?1, ?2, ?3, ?4, X'0000803F00000000000000000000000000000000000000000000000000000000')",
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
                SqliteError::EmbeddingForUnknownNode { id, .. } if id == &ghost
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
            expected_snapshot_start: node.version.snapshot_start,
            expected_content_fingerprint: node.core.content_fingerprint(),
            outcome: EmbeddingOutcome::Embedded(embedding),
        }
    }

    #[tokio::test]
    async fn mixed_band_structural_cas_closes_the_evicted_committed_vector() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/mixed-cas-vector", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let one = Snapshot::committed(1).unwrap();
        let two = Snapshot::committed(2).unwrap();
        let three = Snapshot::committed(3).unwrap();
        let a = located_eligible_node(&artifact, "a", three, "src/a.rs");
        let b = located_eligible_node(&artifact, "b", one, "src/b.rs");
        apply_nodes(&storage, scope.clone(), vec![b.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&b, 0)])
            .await
            .expect("seed B's committed vector");
        apply_nodes(&storage, scope.clone(), vec![a.clone()]).await;

        let mut working_a = a.clone();
        working_a.version = hylla_model::SnapshotWindow::open(Snapshot::working(3, 1).unwrap());
        let mut restated_b = b.clone();
        restated_b.version = hylla_model::SnapshotWindow::open(two).close(three).unwrap();
        storage
            .apply_cas(
                hylla_model::ChangeSet {
                    scope: scope.clone(),
                    evict_file_paths: vec!["src/b.rs".into()],
                    nodes: vec![working_a, restated_b],
                    edges: Vec::new(),
                },
                hylla_storage::CasExpectation {
                    node_id: a.core.id,
                    expected_snapshot_start: three,
                    intent: hylla_storage::CasIntent::Structural {
                        expected_region_hash: a.core.locator.unwrap().region_hash,
                    },
                },
            )
            .await
            .expect("mixed-band structural CAS lands");

        let (scope_kind, artifact_id, branch) = scope_columns(&scope);
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end FROM nodes
                 WHERE scope_kind=?1 AND artifact_id=?2 AND branch=?3 AND node_id=?4
                 ORDER BY snapshot_start",
                (scope_kind, artifact_id, branch, b.core.id.as_str()),
            )
            .await
            .expect("B's node windows");
        let mut windows: Vec<(i64, Option<i64>)> = Vec::new();
        while let Some(row) = rows.next().await.expect("node row") {
            windows.push((row.get(0).unwrap(), end_from_stored(row.get(1).unwrap())));
        }
        assert_eq!(
            windows,
            vec![
                (one.value(), Some(two.value())),
                (two.value(), Some(three.value()))
            ],
            "the eviction closes the old B before the preclosed replacement lands"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &b.core.id).await,
            vec![(one.value(), Some(two.value()))],
            "a working sibling must not hide B's committed eviction from the vector sweep"
        );
    }

    fn rejected_write(node: &hylla_model::Node) -> EmbeddingWrite {
        EmbeddingWrite {
            node_id: node.core.id.clone(),
            facet: EmbeddingFacet::Content,
            expected_snapshot_start: node.version.snapshot_start,
            expected_content_fingerprint: node.core.content_fingerprint(),
            outcome: EmbeddingOutcome::RejectedOverCap,
        }
    }

    async fn apply_nodes(storage: &SqliteStorage, scope: Scope, nodes: Vec<hylla_model::Node>) {
        storage
            .apply(hylla_test_support::fixtures::make_changeset(scope, nodes))
            .await
            .expect("seed exact nodes");
    }

    async fn rejected_flag(storage: &SqliteStorage, scope: &Scope, id: &NodeId) -> bool {
        storage
            .get_node(scope, id)
            .await
            .expect("read target")
            .core
            .embedding_rejected
    }

    async fn scoped_hits(storage: &SqliteStorage, scope: &Scope) -> Vec<SearchHit> {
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
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
        snapshot_start: i64,
    ) {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let changed = storage
            .conn
            .execute_returning(
                &format!(
                    "UPDATE nodes SET snapshot_start = ?5
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND {open}
                 RETURNING 1",
                    open = open_sql("")
                ),
                (scope_kind, artifact_id, branch, id.as_str(), snapshot_start),
            )
            .await
            .expect("rewrite raw node head");
        assert_eq!(changed, 1, "rewrite exactly one raw node head");
    }

    async fn insert_raw_vector_head(
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
        snapshot_start: i64,
    ) {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let row = EmbeddingRow::new(
            ScopeKey::raw(scope_kind, artifact_id, branch),
            id.as_str(),
            "content",
            blob_literal_bytes(AXIS_0_BLOB),
            Window::open(snapshot_start),
        );
        storage
            .conn
            .with_conn_once(move |conn| Ok(row.insert(conn)?))
            .await
            .expect("insert raw vector head");
    }

    /// `vectors_open_at` names each id whose vector window, of any facet,
    /// holds the snapshot asked about, and no other id.
    #[tokio::test]
    async fn vectors_open_at_names_only_ids_whose_window_holds_the_snapshot() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vectors-open-at", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let at = |n: i64| Snapshot::committed(n).expect("committed").value();
        let cases = [
            ("open", "content", Window::open(at(1)), true),
            ("summary-open", "summary", Window::open(at(1)), true),
            (
                "closed-after",
                "content",
                Window::closed(at(1), at(3)),
                true,
            ),
            ("closed-at", "content", Window::closed(at(1), at(2)), false),
            ("opened-after", "content", Window::open(at(3)), false),
        ];
        let id = |name: &str| NodeIdBuilder::new(&artifact).segment(name).build();
        let (scope_kind, artifact_id, branch) = scope_columns(&scope);
        for (name, facet, window, _) in cases {
            let row = EmbeddingRow::new(
                ScopeKey::raw(scope_kind, artifact_id, branch),
                id(name).as_str(),
                facet,
                blob_literal_bytes(AXIS_0_BLOB),
                window,
            );
            storage
                .conn
                .with_conn_once(move |conn| Ok(row.insert(conn)?))
                .await
                .expect("insert raw vector row");
        }
        let mut asked: Vec<NodeId> = cases.iter().map(|(name, ..)| id(name)).collect();
        asked.push(id("no-vector"));
        let open =
            VectorIndex::vectors_open_at(&storage, &scope, &asked, Snapshot::committed(2).unwrap())
                .await
                .expect("read");
        for (name, _, _, want) in cases {
            assert_eq!(open.contains(&id(name)), want, "{name}");
        }
        assert!(!open.contains(&id("no-vector")), "no-vector");
    }

    /// `open_vectors_at` returns, for each id named, the vector of the facet
    /// asked whose window holds the snapshot, its bytes exactly and its
    /// window's start, and nothing for any other id or facet.
    #[tokio::test]
    async fn open_vectors_at_reads_the_named_ids_open_vector_of_one_facet() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/open-vectors-at", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let at = |n: i64| Snapshot::committed(n).expect("committed").value();
        let exact = vec![0.1_f32, -2.5, f32::MIN_POSITIVE, 1e30, -0.0, 3.0, 0.25, 7.5];
        struct Case {
            name: &'static str,
            facet: &'static str,
            window: Window,
            vector: Vec<f32>,
            asked: bool,
            /// Read back as the content vector at snapshot 2.
            read_back: bool,
        }
        let case = |name, facet, window, vector, asked, read_back| Case {
            name,
            facet,
            window,
            vector,
            asked,
            read_back,
        };
        let cases = [
            case(
                "open",
                "content",
                Window::open(at(1)),
                exact.clone(),
                true,
                true,
            ),
            case(
                "summary-only",
                "summary",
                Window::open(at(1)),
                axis(1),
                true,
                false,
            ),
            case(
                "closed-at",
                "content",
                Window::closed(at(1), at(2)),
                axis(2),
                true,
                false,
            ),
            case(
                "closed-after",
                "content",
                Window::closed(at(1), at(3)),
                axis(3),
                true,
                true,
            ),
            case(
                "opened-after",
                "content",
                Window::open(at(3)),
                axis(4),
                true,
                false,
            ),
            case(
                "not-asked",
                "content",
                Window::open(at(1)),
                axis(5),
                false,
                false,
            ),
            case("both", "content", Window::open(at(2)), axis(6), true, true),
            case("both", "summary", Window::open(at(1)), axis(7), true, false),
        ];
        let id = |name: &str| NodeIdBuilder::new(&artifact).segment(name).build();
        let (scope_kind, artifact_id, branch) = scope_columns(&scope);
        for case in &cases {
            let row = EmbeddingRow::new(
                ScopeKey::raw(scope_kind, artifact_id, branch),
                id(case.name).as_str(),
                case.facet,
                embedding_bytes(&case.vector),
                case.window,
            );
            storage
                .conn
                .with_conn_once(move |conn| Ok(row.insert(conn)?))
                .await
                .expect("insert raw vector row");
        }
        let mut asked: Vec<NodeId> = Vec::new();
        for case in cases.iter().filter(|case| case.asked) {
            if !asked.contains(&id(case.name)) {
                asked.push(id(case.name));
            }
        }
        asked.push(id("no-vector"));
        let read = VectorIndex::open_vectors_at(
            &storage,
            &scope,
            EmbeddingFacet::Content,
            &asked,
            Snapshot::committed(2).unwrap(),
        )
        .await
        .expect("read");
        let mut want: Vec<OpenVector> = cases
            .iter()
            .filter(|case| case.read_back)
            .map(|case| OpenVector {
                node_id: id(case.name),
                snapshot_start: Snapshot::new(case.window.start),
                embedding: Some(case.vector.clone()),
            })
            .collect();
        let mut read = read;
        read.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        want.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        assert_eq!(read, want);
        let open = read.iter().find(|v| v.node_id == id("open")).expect("open");
        assert_eq!(
            embedding_bytes(open.embedding.as_deref().expect("readable")),
            embedding_bytes(&exact),
            "the stored bytes come back exactly"
        );
    }

    /// A stored vector that is not whole `f32` components fails no read: it
    /// comes back unread for its own id, and the other ids are read as stored.
    #[tokio::test]
    async fn open_vectors_at_leaves_a_corrupt_vector_unread_and_reads_the_rest() {
        let storage = store().await;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/open-vectors-corrupt", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = |name: &str| NodeIdBuilder::new(&artifact).segment(name).build();
        let start = Snapshot::committed(1).expect("committed");
        let (scope_kind, artifact_id, branch) = scope_columns(&scope);
        // The table's CHECK refuses a vector of the wrong length, so the
        // corrupt row is written with CHECK constraints off.
        for (name, bytes) in [("good", embedding_bytes(&axis(1))), ("corrupt", vec![0; 7])] {
            let row = EmbeddingRow::new(
                ScopeKey::raw(scope_kind, artifact_id, branch),
                id(name).as_str(),
                "content",
                bytes,
                Window::open(start.value()),
            );
            storage
                .conn
                .with_conn_once(move |conn| {
                    conn.pragma_update(None, "ignore_check_constraints", true)?;
                    row.insert(conn)?;
                    conn.pragma_update(None, "ignore_check_constraints", false)?;
                    Ok(())
                })
                .await
                .expect("insert raw vector row");
        }
        let mut read = VectorIndex::open_vectors_at(
            &storage,
            &scope,
            EmbeddingFacet::Content,
            &[id("good"), id("corrupt")],
            start,
        )
        .await
        .expect("a corrupt vector of one id does not fail the read");
        read.sort_by(|a, b| a.node_id.cmp(&b.node_id));
        let got: Vec<(&NodeId, Option<&[f32]>)> = read
            .iter()
            .map(|v| (&v.node_id, v.embedding.as_deref()))
            .collect();
        assert_eq!(
            got,
            vec![
                (&id("corrupt"), None),
                (&id("good"), Some(axis(1).as_slice()))
            ]
        );
    }

    /// A stored vector decodes to the components [`embedding_bytes`] wrote, and
    /// bytes that are not whole `f32` components decode to none, never short.
    #[test]
    fn embedding_from_bytes_reads_only_whole_components() {
        let cases = [
            ("empty", Vec::new(), Some(Vec::new())),
            (
                "round trip",
                embedding_bytes(&[0.1, -2.5, f32::MIN_POSITIVE]),
                Some(vec![0.1, -2.5, f32::MIN_POSITIVE]),
            ),
            ("one byte short", vec![0; 7], None),
            ("one byte over", vec![0; 9], None),
        ];
        for (case, bytes, want) in cases {
            assert_eq!(embedding_from_bytes(&bytes), want, "{case}");
        }
    }

    /// Test-only corruption helper. Duplicate open node rows must remain in a
    /// committed band so this isolates duplicate-HEAD detection from the
    /// separate negative/working-band guards.
    async fn insert_raw_duplicate_open_node(
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
        snapshot_start: i64,
    ) {
        assert!(
            is_embedding_committed_snapshot(Snapshot::new(snapshot_start)),
            "raw duplicate node start stays in the committed band"
        );
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let changed = storage
            .conn
            .execute_returning(
                &format!(
                    "INSERT INTO nodes
                    (scope_kind, artifact_id, branch, node_id, kind, name, file_path,
                     locator_json, snapshot_start, enrichment_json,
                     enrichment_status, review_due, review_pass, content, veracity,
                     embedding_rejected)
                 SELECT scope_kind, artifact_id, branch, node_id, kind, name, file_path,
                        locator_json, ?5, enrichment_json,
                        enrichment_status, review_due, review_pass, content, veracity,
                        embedding_rejected
                 FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                   AND {open}
                 RETURNING 1",
                    open = open_sql("")
                ),
                (scope_kind, artifact_id, branch, id.as_str(), snapshot_start),
            )
            .await
            .expect("insert raw duplicate open node");
        assert_eq!(changed, 1, "duplicate exactly one raw open node");
    }

    async fn open_node_starts(storage: &SqliteStorage, scope: &Scope, id: &NodeId) -> Vec<i64> {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT snapshot_start FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                   AND {open}
                 ORDER BY snapshot_start",
                    open = open_sql("")
                ),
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

    async fn raw_rejected_flag(storage: &SqliteStorage, scope: &Scope, id: &NodeId) -> bool {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT embedding_rejected FROM nodes
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND {open}",
                    open = open_sql("")
                ),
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
        assert!(matches!(err, SqliteError::CasDrift { .. }));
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
            corrupt.expected_snapshot_start = Snapshot::new(corrupt_start);
            let err = storage
                .apply_embedding_outcomes(&scope, vec![embedded_write(&sibling, 0), corrupt])
                .await
                .expect_err("corrupt node head rejects whole batch");
            assert!(
                matches!(err, SqliteError::CasDrift { .. }),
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
                matches!(err, SqliteError::CasDrift { .. }),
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
                     WHERE node_id = '{}' AND {open}
                 ) = 1
                 BEGIN
                     SELECT RAISE(ABORT, 'second embedding rejection after first sibling mutation');
                 END",
                second.core.id.as_str(),
                first.core.id.as_str(),
                open = open_sql(""),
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
                     WHERE node_id = '{}' AND {open}
                 )
                 BEGIN
                     SELECT RAISE(ABORT, 'second vector insert after first sibling write');
                 END",
                second.core.id.as_str(),
                first.core.id.as_str(),
                open = open_sql(""),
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
            matches!(error, SqliteError::Backend(_)),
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
            matches!(&err, SqliteError::CasDrift { detail, .. } if detail == "embedding target has multiple open node rows"),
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
            matches!(&err, SqliteError::CasDrift { detail, .. } if detail == "embedding target has multiple open vector rows"),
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
            Err(SqliteError::CasDrift { .. })
        ));
        assert!(matches!(
            storage
                .apply_embedding_outcomes(&scope, vec![rejected_write(&ineligible)])
                .await,
            Err(SqliteError::CasDrift { .. })
        ));
        assert!(scoped_hits(&storage, &scope).await.is_empty());
    }

    #[tokio::test]
    async fn batch_refuses_bookkeeping_kind_even_with_content() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-bookkeeping", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let sibling = eligible_node(&artifact, "eligible", s1());
        let mut target = eligible_node(&artifact, "anchor", s1());
        target.core.kind = hylla_model::SLOT_ANCHOR_KIND.into();
        apply_nodes(
            &storage,
            scope.clone(),
            vec![sibling.clone(), target.clone()],
        )
        .await;

        let error = storage
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&sibling, 0), embedded_write(&target, 1)],
            )
            .await
            .expect_err("bookkeeping kind refuses despite nonempty content");
        assert!(
            matches!(&error, SqliteError::CasDrift {
                id, cause: CasDriftCause::MalformedIntent, detail
            } if id == &target.core.id && detail == "embedding target is structurally ineligible"),
            "{error:?}"
        );
        for node in [&sibling, &target] {
            assert!(
                embedding_windows(&storage, &scope, &node.core.id)
                    .await
                    .is_empty()
            );
            assert!(!raw_rejected_flag(&storage, &scope, &node.core.id).await);
        }
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&sibling, 0)])
            .await
            .expect("content-bearing sibling remains eligible");
        assert_eq!(
            embedding_windows(&storage, &scope, &sibling.core.id).await,
            vec![(s1().value(), None)]
        );
    }

    #[tokio::test]
    async fn batch_accepts_locator_only_content_embedding() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-locator-only", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let sibling = eligible_node(&artifact, "content-control", s1());
        let mut target = located_eligible_node(&artifact, "located", s1(), "src/located.rs");
        target.core.content = None;
        apply_nodes(
            &storage,
            scope.clone(),
            vec![sibling.clone(), target.clone()],
        )
        .await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&sibling, 0)])
            .await
            .expect("content-bearing control is accepted");
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&target, 1)])
            .await
            .expect("nonempty locator qualifies without stored content");
        for node in [&sibling, &target] {
            assert_eq!(
                embedding_windows(&storage, &scope, &node.core.id).await,
                vec![(s1().value(), None)]
            );
            assert!(!raw_rejected_flag(&storage, &scope, &node.core.id).await);
        }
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
            SqliteError::EmbeddingDimensionMismatch { .. }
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
                    SqliteError::EmbeddingNonFinite {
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

    /// Eight components as raw IEEE-754 bit patterns, chosen so each one's four
    /// bytes read differently in either byte order.
    const LITERAL_BITS: [u32; TEST_DIM] = [
        0x3F80_0000,
        0xBF00_0000,
        0x4049_0FDB,
        0x8000_0000,
        0x0000_0001,
        0x7F7F_FFFF,
        0x3EAA_AAAB,
        0xC2F6_E979,
    ];

    /// [`LITERAL_BITS`] as the column must hold it, written out by hand: four
    /// bytes per component, least significant first, nothing before or after.
    const LITERAL_STORED: [u8; 4 * TEST_DIM] = [
        0x00, 0x00, 0x80, 0x3F, 0x00, 0x00, 0x00, 0xBF, 0xDB, 0x0F, 0x49, 0x40, 0x00, 0x00, 0x00,
        0x80, 0x01, 0x00, 0x00, 0x00, 0xFF, 0xFF, 0x7F, 0x7F, 0xAB, 0xAA, 0xAA, 0x3E, 0x79, 0xE9,
        0xF6, 0xC2,
    ];

    /// The literal vector turned by `shift` components, beside the bytes that
    /// turn must store, so each write below carries a vector of its own.
    fn literal_vector(shift: usize) -> (Vec<f32>, rusqlite::types::Value) {
        let mut bits = LITERAL_BITS;
        bits.rotate_left(shift);
        let mut stored = LITERAL_STORED;
        stored.rotate_left(4 * shift);
        (
            bits.into_iter().map(f32::from_bits).collect(),
            rusqlite::types::Value::Blob(stored.to_vec()),
        )
    }

    fn literal_write(node: &hylla_model::Node, embedding: Vec<f32>) -> EmbeddingWrite {
        let mut write = embedded_write(node, 0);
        write.outcome = EmbeddingOutcome::Embedded(embedding);
        write
    }

    /// Every window of one identity, oldest first, with the embedding exactly
    /// as the engine holds it: storage class and bytes.
    async fn stored_embeddings(
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
    ) -> Vec<(i64, Option<i64>, rusqlite::types::Value)> {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_start, snapshot_end, embedding FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                 ORDER BY snapshot_start",
                (scope_kind, artifact_id, branch, id.as_str()),
            )
            .await
            .expect("stored embedding query");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("stored embedding row") {
            out.push((
                row.get(0).expect("start"),
                end_from_stored(row.get(1).expect("end")),
                row.get_value(2).expect("embedding as stored"),
            ));
        }
        out
    }

    /// A database written before this adapter holds each vector as a blob of
    /// headerless little-endian `f32`s, and a reader of the column takes that
    /// form on trust. The expectation is literal bytes because an encoder and a
    /// decoder changed together still round-trip, so no search result can see
    /// the form move. One write per statement of the production writer that
    /// binds a vector.
    #[tokio::test]
    async fn an_embedding_is_stored_as_headerless_little_endian_f32_bytes() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embed-stored-bytes", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let v1 = Snapshot::committed(1).expect("v1");
        let v2 = Snapshot::committed(2).expect("v2");
        let first = eligible_node(&artifact, "target", v1);
        apply_nodes(&storage, scope.clone(), vec![first.clone()]).await;

        let (opened, opened_stored) = literal_vector(0);
        storage
            .apply_embedding_outcomes(&scope, vec![literal_write(&first, opened)])
            .await
            .expect("first vector");
        assert_eq!(
            stored_embeddings(&storage, &scope, &first.core.id).await,
            vec![(v1.value(), None, opened_stored)],
            "the insert that opens an identity's first window"
        );

        let (rewritten, rewritten_stored) = literal_vector(3);
        storage
            .apply_embedding_outcomes(&scope, vec![literal_write(&first, rewritten)])
            .await
            .expect("same-snapshot vector");
        assert_eq!(
            stored_embeddings(&storage, &scope, &first.core.id).await,
            vec![(v1.value(), None, rewritten_stored)],
            "the update that overwrites an open window in place"
        );

        // Applying a node at a later snapshot retires its open vector, so the
        // writer only meets an older open head when one is seeded beneath it.
        let later = eligible_node(&artifact, "stale-head", v2);
        apply_nodes(&storage, scope.clone(), vec![later.clone()]).await;
        insert_raw_vector_head(&storage, &scope, &later.core.id, v1.value()).await;
        let mut seeded = vec![0_u8; 4 * TEST_DIM];
        seeded[2..4].copy_from_slice(&[0x80, 0x3F]);
        let (superseding, superseding_stored) = literal_vector(5);
        storage
            .apply_embedding_outcomes(&scope, vec![literal_write(&later, superseding)])
            .await
            .expect("vector over an older open head");
        assert_eq!(
            stored_embeddings(&storage, &scope, &later.core.id).await,
            vec![
                (
                    v1.value(),
                    Some(v2.value()),
                    rusqlite::types::Value::Blob(seeded)
                ),
                (v2.value(), None, superseding_stored),
            ],
            "the insert that supersedes an older head, which keeps its own bytes"
        );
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
        stale.expected_snapshot_start = Snapshot::committed(2).expect("v2");

        assert!(matches!(
            storage
                .apply_embedding_outcomes(&scope, vec![embedded_write(&a, 0), stale])
                .await,
            Err(SqliteError::CasDrift { .. })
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
            Err(SqliteError::CasDrift { .. })
        ));
        assert_eq!(
            embedding_windows(&storage, &scope, &node.core.id).await,
            vec![(v2.value(), None)]
        );
        assert!(!rejected_flag(&storage, &scope, &node.core.id).await);
    }

    /// Two handles on one file, each opened as every host opens the corpus:
    /// with a declared contention policy.
    async fn racing_pair(path: &std::path::Path, declared: bool) -> (SqliteStorage, SqliteStorage) {
        let open = |path: std::path::PathBuf| async move {
            if declared {
                SqliteStorage::open_local_waiting(path).await
            } else {
                SqliteStorage::open_local(path).await.expect("open")
            }
        };
        (
            open(path.to_path_buf()).await,
            open(path.to_path_buf()).await,
        )
    }

    /// Two independently opened handles (distinct database connections) race
    /// terminal outcomes. Under the declared contention policy SQLite
    /// serializes them, so BOTH commit, in either order, and the durable state
    /// is XOR coherent. This does not exercise or close AF17's unsupported
    /// cloned-single-connection concurrent-multiwriter shape.
    #[tokio::test]
    async fn two_handle_vector_reject_race_never_leaves_vector_and_reject() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("embed-outcome-race.db");
        let (a, b) = racing_pair(&path, true).await;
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
            vector_result.is_ok() && reject_result.is_ok(),
            "both outcomes must commit under the declared policy: vector {vector_result:?}, \
             reject {reject_result:?}"
        );
        let rejected = rejected_flag(&a, &scope, &node.core.id).await;
        let has_vector = !scoped_hits(&a, &scope).await.is_empty();
        assert_ne!(
            rejected, has_vector,
            "durable state is exactly vector XOR rejected"
        );
    }

    /// The same race with NO declared policy: neither handle waits, so either
    /// may be refused, both included, but every refusal is the typed
    /// undeclared-contention error naming the file, never a raw driver error,
    /// and the durable state stays XOR coherent.
    #[tokio::test]
    async fn an_undeclared_two_handle_race_refuses_only_with_typed_contention() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("embed-outcome-race.db");
        let (a, b) = racing_pair(&path, false).await;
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
        for result in [&vector_result, &reject_result] {
            if let Err(err) = result {
                assert!(
                    matches!(
                        err,
                        SqliteError::WriteContentionUndeclared { database, .. }
                            if database.ends_with("embed-outcome-race.db")
                    ),
                    "a refusal must be the typed undeclared contention: {err:?}"
                );
            }
        }
        let rejected = rejected_flag(&a, &scope, &node.core.id).await;
        let has_vector = !scoped_hits(&a, &scope).await.is_empty();
        match (vector_result.is_ok(), reject_result.is_ok()) {
            (false, false) => assert!(!rejected && !has_vector, "nothing landed"),
            _ => assert_ne!(
                rejected, has_vector,
                "durable state is exactly vector XOR rejected"
            ),
        }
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
            matches!(&error, SqliteError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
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
            matches!(&error, SqliteError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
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
        let configured = SqliteStorage::open_local(&path).await.expect("configured");
        configured
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("dim"))
            .expect("configure");
        configured.ensure_schema().await.expect("schema");
        let unconfigured = SqliteStorage::open_local(&path)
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
    async fn store_with_no_orphan_embeddings(artifact: &ArtifactRef) -> SqliteStorage {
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

    /// What a staged write transaction does once its body returns.
    #[derive(Clone, Copy)]
    enum Staged {
        /// Rolled back: the body's observations are all that leave it.
        Discard,
        /// Committed, so later reads through the store see it.
        Keep,
    }

    /// Runs `body` inside ONE write transaction on the store's connection, so a
    /// fixture can stage rows no write path mints, run a sweep over them, and
    /// read the sweep's effect before the transaction ends.
    async fn in_write_tx<T: Send + 'static>(
        storage: &SqliteStorage,
        staged: Staged,
        body: impl FnOnce(&Connection) -> T + Send + 'static,
    ) -> T {
        storage
            .conn
            .with_conn_once(move |conn| {
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let out = body(&tx);
                match staged {
                    Staged::Discard => tx.rollback()?,
                    Staged::Keep => tx.commit()?,
                }
                Ok(out)
            })
            .await
            .expect("staged transaction")
    }

    /// Inserts an OPEN `nodes` row DIRECTLY in `tx`.
    fn insert_open_node_raw(tx: &Connection, scope: &Scope, id: &NodeId, start: i64) {
        let (sk, aid, br) = scope_columns(scope);
        NodeRow::new(ScopeKey::raw(sk, aid, br), id.as_str(), Window::open(start))
            .kind("fn")
            .name("marker")
            .insert(tx)
            .expect("open node insert");
    }

    /// Inserts an open marker node DIRECTLY in `tx`, so a rolled-back
    /// transaction is provable by the marker's absence afterwards.
    fn insert_marker(tx: &Connection, scope: &Scope, id: &NodeId) {
        insert_open_node_raw(tx, scope, id, s1().value());
    }

    /// Every stored `(snapshot_start, snapshot_end)` embedding window for `id`,
    /// read INSIDE `tx` so an uncommitted sweep's effect is observable.
    fn embedding_windows_in_tx(
        tx: &Connection,
        scope: &Scope,
        id: &NodeId,
    ) -> Vec<(i64, Option<i64>)> {
        let (sk, aid, br) = scope_columns(scope);
        let mut stmt = tx
            .prepare(
                "SELECT snapshot_start, snapshot_end FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                 ORDER BY snapshot_start",
            )
            .expect("embedding window query");
        stmt.query_map((sk, aid, br, id.as_str()), |row| {
            Ok((row.get(0)?, end_from_stored(row.get(1)?)))
        })
        .expect("embedding window rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("embedding window row")
    }

    async fn open_marker_exists(storage: &SqliteStorage, scope: &Scope, id: &NodeId) -> bool {
        !open_node_starts(storage, scope, id).await.is_empty()
    }

    /// Closes the sole `nodes` row for `id` at a RAW endpoint no committed
    /// write path can mint, leaving its embedding row open. Direct SQL because
    /// the point is an endpoint the domain types refuse.
    fn close_node_raw(tx: &Connection, scope: &Scope, id: &NodeId, snapshot_end: i64) {
        let (sk, aid, br) = scope_columns(scope);
        let changed = returned_rows(
            tx,
            &format!(
                "UPDATE nodes SET snapshot_end = ?5
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND {open}
                 RETURNING 1",
                open = open_sql("")
            ),
            (sk, aid, br, id.as_str(), snapshot_end),
        )
        .expect("raw node close");
        assert_eq!(changed, 1, "exactly one open node row closed");
    }

    /// Deletes every `nodes` row for `id` DIRECTLY in `tx`. The vector schema
    /// carries no foreign key, so an embedding whose identity has no history at
    /// all is a real reachable state rather than a hypothetical.
    fn delete_node_rows_raw(tx: &Connection, scope: &Scope, id: &NodeId) {
        let (sk, aid, br) = scope_columns(scope);
        tx.execute(
            "DELETE FROM nodes
             WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4",
            (sk, aid, br, id.as_str()),
        )
        .expect("raw node delete");
    }

    /// Moves the sole open embedding row for `id` to `start`, so a fixture can
    /// place an embedding in a generation later than the one it was minted in.
    fn rewrite_open_embedding_start(tx: &Connection, scope: &Scope, id: &NodeId, start: i64) {
        let (sk, aid, br) = scope_columns(scope);
        let changed = returned_rows(
            tx,
            &format!(
                "UPDATE node_embeddings SET snapshot_start = ?5
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND {open}
                 RETURNING 1",
                open = open_sql("")
            ),
            (sk, aid, br, id.as_str(), start),
        )
        .expect("raw embedding start rewrite");
        assert_eq!(changed, 1, "exactly one open embedding row moved");
    }

    /// THE GENERATION ORACLE: an identity CLOSED, REOPENED and CLOSED AGAIN
    /// retires a first-generation embedding at ITS OWN bounding close, not at
    /// the identity's latest one. An endpoint reduced over the identity's whole
    /// history leaves the stale vector valid across the reopened generation.
    #[tokio::test]
    async fn a_first_generation_embedding_retires_at_its_own_bounding_close() {
        let layout = crate::window::Layout::NullOpen;
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-generation", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let s2 = Snapshot::committed(2).expect("committed(2)");
        let s3 = Snapshot::committed(3).expect("committed(3)");
        let s4 = Snapshot::committed(4).expect("committed(4)");

        let (swept, windows) = in_write_tx(&storage, Staged::Discard, {
            let (scope, sound) = (scope.clone(), sound.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                close_node_raw(tx, &scope, &sound, s2.value());
                insert_open_node_raw(tx, &scope, &sound, s3.value());
                close_node_raw(tx, &scope, &sound, s4.value());
                let swept = sweep_orphan_embedding_windows(
                    tx,
                    layout,
                    sk,
                    aid,
                    br,
                    std::slice::from_ref(&sound),
                )
                .expect("a bounded first-generation embedding is this sweep's work");
                (swept, embedding_windows_in_tx(tx, &scope, &sound))
            }
        })
        .await;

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
        let layout = crate::window::Layout::NullOpen;
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-live-gen", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let s2 = Snapshot::committed(2).expect("committed(2)");
        let s3 = Snapshot::committed(3).expect("committed(3)");

        let (swept, windows) = in_write_tx(&storage, Staged::Discard, {
            let (scope, sound) = (scope.clone(), sound.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                close_node_raw(tx, &scope, &sound, s2.value());
                insert_open_node_raw(tx, &scope, &sound, s3.value());
                rewrite_open_embedding_start(tx, &scope, &sound, s3.value());
                let swept = sweep_orphan_embedding_windows(
                    tx,
                    layout,
                    sk,
                    aid,
                    br,
                    std::slice::from_ref(&sound),
                )
                .expect("a live generation is not an orphan");
                (swept, embedding_windows_in_tx(tx, &scope, &sound))
            }
        })
        .await;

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
        let layout = crate::window::Layout::NullOpen;
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-unparented", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();

        let error = in_write_tx(&storage, Staged::Discard, {
            let (scope, sound) = (scope.clone(), sound.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                delete_node_rows_raw(tx, &scope, &sound);
                sweep_orphan_embedding_windows(
                    tx,
                    layout,
                    sk,
                    aid,
                    br,
                    std::slice::from_ref(&sound),
                )
                .expect_err("an unparented embedding row must fail loud")
            }
        })
        .await;

        assert!(
            matches!(&error, SqliteError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
                if *id == sound && detail.contains("no node window containing")),
            "an unparented row is a typed per-node CasDrift: {error:?}"
        );
    }

    /// A NEGATIVE bounding close is corruption this crate refuses to propagate:
    /// it fails loud instead of becoming a durable `snapshot_end`.
    #[tokio::test]
    async fn a_negative_bounding_close_fails_loud_rather_than_becoming_a_version_end() {
        let layout = crate::window::Layout::NullOpen;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-empty-negative", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();

        let (error, windows) = in_write_tx(&storage, Staged::Discard, {
            let (scope, sound) = (scope.clone(), sound.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                close_node_raw(tx, &scope, &sound, -1);
                let error = sweep_orphan_embedding_windows(
                    tx,
                    layout,
                    sk,
                    aid,
                    br,
                    std::slice::from_ref(&sound),
                )
                .expect_err("a corrupt endpoint must fail loud");
                (error, embedding_windows_in_tx(tx, &scope, &sound))
            }
        })
        .await;

        assert!(
            matches!(&error, SqliteError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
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
        let layout = crate::window::Layout::NullOpen;
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-empty-working", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();

        let working = Snapshot::working(1, 1).expect("working band");
        let (swept, windows) = in_write_tx(&storage, Staged::Discard, {
            let (scope, sound) = (scope.clone(), sound.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                close_node_raw(tx, &scope, &sound, working.value());
                let swept = sweep_orphan_embedding_windows(
                    tx,
                    layout,
                    sk,
                    aid,
                    br,
                    std::slice::from_ref(&sound),
                )
                .expect("a working-band overlay close is not this sweep's work");
                (swept, embedding_windows_in_tx(tx, &scope, &sound))
            }
        })
        .await;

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
        let layout = crate::window::Layout::NullOpen;
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-reopened", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let reopen = Snapshot::committed(2).expect("committed(2)");

        let (swept, windows) = in_write_tx(&storage, Staged::Discard, {
            let (scope, sound) = (scope.clone(), sound.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                close_node_raw(tx, &scope, &sound, reopen.value());
                insert_open_node_raw(tx, &scope, &sound, reopen.value());
                let swept = sweep_orphan_embedding_windows(
                    tx,
                    layout,
                    sk,
                    aid,
                    br,
                    std::slice::from_ref(&sound),
                )
                .expect("a bounded prior generation is this sweep's work");
                (swept, embedding_windows_in_tx(tx, &scope, &sound))
            }
        })
        .await;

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

    /// The plain `apply` route's OTHER close: a node re-versioned by a new
    /// row, with no eviction, closes its prior window, and the write's sweep
    /// closes that window's vector at the same snapshot. No eviction plan
    /// covers this close, so only the sweep can retire the vector.
    #[tokio::test]
    async fn plain_apply_reversion_closes_the_prior_generation_vector() {
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-route-reversion", "main")
            .expect("artifact");
        let storage = store().await;
        let scope = Scope::Artifact(artifact.clone());
        let first = located_eligible_node(&artifact, "changed", s1(), "src/changed.rs");
        apply_nodes(&storage, scope.clone(), vec![first.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&first, 0)])
            .await
            .expect("seed the first generation's vector");

        let c2 = Snapshot::committed(2).expect("c2");
        let mut second = located_eligible_node(&artifact, "changed", c2, "src/changed.rs");
        second.core.content = Some("changed content for the second generation".into());
        apply_nodes(&storage, scope.clone(), vec![second]).await;

        assert_eq!(
            open_node_starts(&storage, &scope, &first.core.id).await,
            vec![c2.value()],
            "the write re-versioned the node"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &first.core.id).await,
            vec![(s1().value(), Some(c2.value()))],
            "the write that closed the node's window closed its vector"
        );
    }

    /// A write sweeps only the identities IT closed: an orphan an older build
    /// left beside it stays open through the write, and the next open of the
    /// store retires it at its own node's close. Each half fails alone: a
    /// write that reads the whole scope retires the orphan early, and an open
    /// that sweeps nothing leaves it serving at HEAD.
    #[tokio::test]
    async fn an_older_builds_orphan_waits_for_the_open_time_sweep() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-open-time", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("open-time-sweep.sqlite3");
        let dim = NonZeroU32::new(TEST_DIM as u32).expect("dim > 0");
        let first_open = SqliteStorage::open_local(&path).await.expect("open");
        first_open.configure_embedding_dim(dim).expect("configure");
        first_open.ensure_schema().await.expect("schema");

        let left = located_eligible_node(&artifact, "left-behind", s1(), "src/left.rs");
        let doomed = located_eligible_node(&artifact, "doomed", s1(), "src/doomed.rs");
        apply_nodes(
            &first_open,
            scope.clone(),
            vec![left.clone(), doomed.clone()],
        )
        .await;
        first_open
            .apply_embedding_outcomes(
                &scope,
                vec![embedded_write(&left, 0), embedded_write(&doomed, 1)],
            )
            .await
            .expect("seed both vectors");

        // What an older build's write left: the node window closed, its
        // vector still open. Direct SQL, because no write here can make it.
        let c2 = Snapshot::committed(2).expect("c2");
        let (sk, aid, br) = scope_columns(&scope);
        let closed = first_open
            .conn
            .execute_returning(
                &format!(
                    "UPDATE nodes SET snapshot_end = ?5
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = ?4 AND {open}
                 RETURNING 1",
                    open = open_sql("")
                ),
                (sk, aid, br, left.core.id.as_str(), c2.value()),
            )
            .await
            .expect("an older build's close");
        assert_eq!(closed, 1, "exactly one node window closed behind the store");

        let c3 = Snapshot::committed(3).expect("c3");
        first_open
            .apply(eviction_changeset(&artifact, "src/doomed.rs", c3))
            .await
            .expect("a write closing an unrelated node");
        assert_eq!(
            embedding_windows(&first_open, &scope, &doomed.core.id).await,
            vec![(s1().value(), Some(c3.value()))],
            "the write closed the vector of the node it closed"
        );
        assert_eq!(
            embedding_windows(&first_open, &scope, &left.core.id).await,
            vec![(s1().value(), None)],
            "SCOPE: a write reads only the identities it closed, never the whole scope"
        );

        let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
        reopened.configure_embedding_dim(dim).expect("configure");
        reopened
            .ensure_schema()
            .await
            .expect("schema, with the open-time sweep");
        assert_eq!(
            embedding_windows(&reopened, &scope, &left.core.id).await,
            vec![(s1().value(), Some(c2.value()))],
            "the open-time sweep retired the orphan at its own node's close"
        );
        assert_eq!(
            embedding_windows(&reopened, &scope, &doomed.core.id).await,
            vec![(s1().value(), Some(c3.value()))],
            "the open-time sweep leaves a retired vector as it is"
        );
    }

    /// The open-time sweep leaves alone an open vector no node window bounds:
    /// it has no close to retire at, and the pre-window migration makes such
    /// rows for the embedding writer to supersede. Refusing it would stop a
    /// migrated store from opening at all.
    #[tokio::test]
    async fn the_open_time_sweep_leaves_an_unbounded_vector_and_the_store_opens() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-open-unbounded", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("no-window").build();
        let storage = store().await;
        insert_raw_vector_head(&storage, &scope, &id, s1().value()).await;
        let orphan = located_eligible_node(&artifact, "repairable", s1(), "src/repairable.rs");
        apply_nodes(&storage, scope.clone(), vec![orphan.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&orphan, 0)])
            .await
            .expect("seed the repairable orphan's vector");
        let close = Snapshot::committed(2).expect("close");
        in_write_tx(&storage, Staged::Keep, {
            let (scope, orphan_id) = (scope.clone(), orphan.core.id.clone());
            move |tx| close_node_raw(tx, &scope, &orphan_id, close.value())
        })
        .await;

        storage
            .ensure_schema()
            .await
            .expect("an unbounded vector does not stop the store opening");
        assert_eq!(
            storage.embedding_sweep_warning(),
            None,
            "an unbounded vector is not a failed repair"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &orphan.core.id).await,
            vec![(s1().value(), Some(close.value()))],
            "the same open repairs a bounded orphan beside the unbounded vector"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &id).await,
            vec![(s1().value(), None)],
            "no close exists to retire it at, so it stays as it was"
        );
    }

    /// The open-vector-head preflight selects `snapshot_end IS NULL`, so a CLOSED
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
            matches!(&err, SqliteError::CasDrift { id, cause: CasDriftCause::WindowOverlap, detail }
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
        let layout = crate::window::Layout::NullOpen;
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-overlap", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let s3 = Snapshot::committed(3).expect("committed(3)");
        let s4 = Snapshot::committed(4).expect("committed(4)");

        let (error, windows) = in_write_tx(&storage, Staged::Discard, {
            let (scope, sound) = (scope.clone(), sound.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                // CLOSED [s1,s4) plus OPEN [s3,HEAD), both containing an
                // embedding at s3. Seeded by direct SQL because the `nodes`
                // primary key forbids duplicate STARTS and permits overlapping
                // WINDOWS.
                close_node_raw(tx, &scope, &sound, s4.value());
                insert_open_node_raw(tx, &scope, &sound, s3.value());
                rewrite_open_embedding_start(tx, &scope, &sound, s3.value());
                let error = sweep_orphan_embedding_windows(
                    tx,
                    layout,
                    sk,
                    aid,
                    br,
                    std::slice::from_ref(&sound),
                )
                .expect_err("an embedding inside two node windows must fail loud");
                (error, embedding_windows_in_tx(tx, &scope, &sound))
            }
        })
        .await;

        assert!(
            matches!(&error, SqliteError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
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
    /// embedding row's identity rather than on the previous row. The
    /// whole-scope sweep refuses each one once and stamps neither.
    #[tokio::test]
    async fn two_multiplied_embeddings_are_each_refused_however_their_matches_are_ordered() {
        let layout = crate::window::Layout::NullOpen;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-overlap-interleaved", "main").unwrap();
        let storage = store().await;
        let scope = Scope::Artifact(artifact.clone());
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

        let (outcome, alpha_windows, beta_windows) = in_write_tx(&storage, Staged::Discard, {
            let scope = scope.clone();
            let (alpha_id, beta_id) = (alpha.core.id.clone(), beta.core.id.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                // Both identities get CLOSED [s1,s4) plus OPEN [s3,HEAD) around
                // an embedding at s3, so each is multiplied and the four
                // candidate rows interleave whenever the ordering leads with a
                // window key.
                for id in [&alpha_id, &beta_id] {
                    close_node_raw(tx, &scope, id, s4.value());
                    insert_open_node_raw(tx, &scope, id, s3.value());
                    rewrite_open_embedding_start(tx, &scope, id, s3.value());
                }
                // The whole-scope read: per-identity reads never interleave
                // two identities' matches, so only it can grade the keying.
                let outcome = sweep_every_orphan_embedding_window(tx, layout, sk, aid, br);
                // Read the swept state BEFORE unwrapping, so a detection that
                // processes the multiplied rows as distinct is observed by the
                // WINDOW assertion rather than only by an `expect_err` panic
                // that never reaches it.
                (
                    outcome,
                    embedding_windows_in_tx(tx, &scope, &alpha_id),
                    embedding_windows_in_tx(tx, &scope, &beta_id),
                )
            }
        })
        .await;

        assert_eq!(
            (alpha_windows, beta_windows),
            (vec![(s3.value(), None)], vec![(s3.value(), None)]),
            "a multiplied row was stamped with an endpoint instead of refused"
        );
        let outcome = outcome.expect("the whole-scope sweep refuses rows, never the scope");
        assert_eq!(outcome.retired, 0, "no multiplied row is retired");
        let mut refused: Vec<&str> = outcome
            .refused
            .iter()
            .map(|row| row.node_id.as_str())
            .collect();
        refused.sort_unstable();
        let mut expected = vec![alpha.core.id.as_str(), beta.core.id.as_str()];
        expected.sort_unstable();
        assert_eq!(
            refused, expected,
            "each multiplied row is refused once, by its own identity"
        );
        for row in &outcome.refused {
            assert!(
                row.reason.contains("more than one node window")
                    && row
                        .reason
                        .contains(&format!("[{},{})", s1().value(), s4.value()))
                    && row.reason.contains(&format!("[{},HEAD)", s3.value())),
                "the refusal names both windows: {row:?}"
            );
        }
    }

    /// RULING 1: a store whose open-time sweep meets a corrupt row still
    /// opens. The row stays open, the store holds one typed warning naming
    /// it, and the next write that closes that node refuses loud. Each half
    /// fails alone: an open that refuses the row fails the first assertion,
    /// and a write that skips the row commits.
    #[tokio::test]
    async fn a_corrupt_row_at_open_warns_and_a_closing_write_still_refuses() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-open-corrupt", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let storage = store().await;
        let first = located_eligible_node(&artifact, "corrupt", s1(), "src/corrupt.rs");
        let id = first.core.id.clone();
        apply_nodes(&storage, scope.clone(), vec![first.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&first, 0)])
            .await
            .expect("seed the vector");

        // The first window gets a NEGATIVE close, which no write path mints,
        // and a later generation opens beside it. The vector at s1 is bounded
        // only by the corrupt window.
        in_write_tx(&storage, Staged::Keep, {
            let (scope, id) = (scope.clone(), id.clone());
            move |tx| close_node_raw(tx, &scope, &id, -1)
        })
        .await;
        let c2 = Snapshot::committed(2).expect("c2");
        let mut second = located_eligible_node(&artifact, "corrupt", c2, "src/corrupt.rs");
        second.core.content = Some("second generation".into());
        apply_nodes(&storage, scope.clone(), vec![second]).await;
        assert_eq!(
            storage.embedding_sweep_warning(),
            None,
            "no warning before the open that meets the row"
        );

        storage
            .ensure_schema()
            .await
            .expect("a corrupt row does not stop the store opening");
        let warning = storage
            .embedding_sweep_warning()
            .expect("the open holds a typed warning");
        assert_eq!(warning.refused.len(), 1, "one row refused: {warning:?}");
        let row = &warning.refused[0];
        assert_eq!(
            (
                row.scope_kind.as_str(),
                row.artifact_id.as_str(),
                row.branch.as_str()
            ),
            (
                "artifact",
                artifact.artifact_id.as_str(),
                artifact.branch.as_str()
            )
        );
        assert_eq!(row.node_id, id.as_str());
        assert_eq!(row.facet, "content");
        assert_eq!(row.snapshot_start, s1().value());
        assert!(row.reason.contains("corrupt close -1"), "{row:?}");
        assert!(
            warning.to_string().contains(id.as_str()),
            "the shown text names the row: {warning}"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &id).await,
            vec![(s1().value(), None)],
            "the refused row is left as it was"
        );

        let c3 = Snapshot::committed(3).expect("c3");
        let mut third = located_eligible_node(&artifact, "corrupt", c3, "src/corrupt.rs");
        third.core.content = Some("third generation".into());
        let error = storage
            .apply(hylla_test_support::fixtures::make_changeset(
                scope.clone(),
                vec![third],
            ))
            .await
            .expect_err("a write closing that node refuses the corrupt row");
        assert!(
            matches!(&error, SqliteError::CasDrift { id: got, cause: CasDriftCause::CorruptHistory, detail }
                if *got == id && detail.contains("corrupt close -1")),
            "typed per-node refusal: {error:?}"
        );
        assert_eq!(
            open_node_starts(&storage, &scope, &id).await,
            vec![c2.value()],
            "the refused write rolled back"
        );
    }

    /// The open-time sweep reads every row of a migrated legacy store, whose
    /// node ids this build may not parse. It compares stored strings, so such
    /// a row is swept like any other and the store opens with no warning.
    #[tokio::test]
    async fn the_open_time_sweep_retires_a_row_whose_id_does_not_parse() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-open-raw-id", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let storage = store().await;
        let (sk, aid, br) = scope_columns(&scope);
        let c2 = Snapshot::committed(2).expect("c2");
        let node = NodeRow::new(
            ScopeKey::raw(sk, aid, br),
            "legacy/one",
            Window::closed(s1().value(), c2.value()),
        )
        .kind("fn")
        .name("legacy");
        storage
            .conn
            .with_conn_once(move |conn| Ok(node.insert(conn)?))
            .await
            .expect("a closed legacy node");
        let vector = EmbeddingRow::new(
            ScopeKey::raw(sk, aid, br),
            "legacy/one",
            "content",
            blob_literal_bytes(AXIS_0_BLOB),
            Window::open(s1().value()),
        );
        storage
            .conn
            .with_conn_once(move |conn| Ok(vector.insert(conn)?))
            .await
            .expect("its open vector");

        storage
            .ensure_schema()
            .await
            .expect("an id this build cannot parse does not stop the open");
        assert_eq!(storage.embedding_sweep_warning(), None);
        let mut rows = storage
            .conn
            .query(
                "SELECT snapshot_end FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3
                   AND node_id = 'legacy/one'",
                (sk, aid, br),
            )
            .await
            .expect("read the legacy vector");
        let end: Option<i64> = rows
            .next()
            .await
            .expect("row")
            .expect("one row")
            .get(0)
            .map(end_from_stored)
            .expect("version_end");
        assert_eq!(end, Some(c2.value()), "retired at its node's own close");
    }

    /// Any error in the open-time sweep, here a badly typed row, still lets
    /// the store open. The sweep rolls back whole, so an orphan in a scope it
    /// swept first is NOT retired by that open, and its epoch stays; the
    /// store holds one warning carrying the error. The control: with the bad
    /// row gone, the next open retires the orphan, so the rollback is what
    /// kept it open.
    #[tokio::test]
    async fn a_badly_typed_row_at_open_warns_and_the_sweep_rolls_back() {
        // Scopes sweep in artifact-id order, so the orphan's scope runs first.
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-open-a-orphan", "main").expect("artifact");
        let bad =
            ArtifactRef::new("github.com/hylla-io/sweep-open-z-badtype", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let bad_scope = Scope::Artifact(bad.clone());
        let storage = store().await;
        let left = located_eligible_node(&artifact, "left-behind", s1(), "src/left.rs");
        apply_nodes(&storage, scope.clone(), vec![left.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&left, 0)])
            .await
            .expect("seed the orphan-to-be");
        let c2 = Snapshot::committed(2).expect("c2");
        in_write_tx(&storage, Staged::Keep, {
            let (scope, id) = (scope.clone(), left.core.id.clone());
            move |tx| close_node_raw(tx, &scope, &id, c2.value())
        })
        .await;
        // node_embeddings is not STRICT, so an INTEGER column keeps TEXT.
        let (sk, aid, br) = scope_columns(&bad_scope);
        storage
            .conn
            .execute(
                "INSERT INTO node_embeddings
                    (scope_kind, artifact_id, branch, node_id, facet, embedding,
                     snapshot_start)
                 VALUES (?1, ?2, ?3, 'bad@one', 'content', X'0000803F00000000000000000000000000000000000000000000000000000000', 'not-a-number')",
                (sk, aid, br),
            )
            .await
            .expect("a badly typed open vector");
        let before = storage
            .artifact_mutation_epoch(&artifact)
            .await
            .expect("epoch");

        storage
            .ensure_schema()
            .await
            .expect("a badly typed row does not stop the store opening");
        let warning = storage
            .embedding_sweep_warning()
            .expect("the open holds a typed warning");
        let failure = warning
            .failure
            .as_deref()
            .expect("the warning carries the error");
        assert!(failure.contains("Invalid column type"), "{failure}");
        assert!(warning.refused.is_empty(), "{warning:?}");
        assert!(
            warning.to_string().contains("rolled back") && warning.to_string().contains(failure),
            "the shown text says the sweep rolled back and why: {warning}"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &left.core.id).await,
            vec![(s1().value(), None)],
            "the rollback undid the retirement in the scope swept first"
        );
        assert_eq!(
            storage
                .artifact_mutation_epoch(&artifact)
                .await
                .expect("epoch"),
            before,
            "the rollback undid the epoch bump too"
        );

        storage
            .conn
            .execute(
                "DELETE FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3",
                (sk, aid, br),
            )
            .await
            .expect("remove the badly typed row");
        storage.ensure_schema().await.expect("open, clean");
        assert_eq!(
            storage.embedding_sweep_warning(),
            None,
            "a clean open clears it"
        );
        assert_eq!(
            embedding_windows(&storage, &scope, &left.core.id).await,
            vec![(s1().value(), Some(c2.value()))],
            "with the bad row gone, the open retires the orphan"
        );
    }

    /// RULING 2: a retirement at open moves the artifact's mutation epoch
    /// once, as a write does; an open that retires nothing leaves every epoch
    /// as it was. A planner holding the old epoch must see the change.
    #[tokio::test]
    async fn the_open_time_sweep_bumps_the_epoch_only_when_it_retired() {
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-open-epoch", "main").expect("artifact");
        let quiet =
            ArtifactRef::new("github.com/hylla-io/sweep-open-quiet", "main").expect("artifact");
        let scope = Scope::Artifact(artifact.clone());
        let quiet_scope = Scope::Artifact(quiet.clone());
        let storage = store().await;
        let left = located_eligible_node(&artifact, "left-behind", s1(), "src/left.rs");
        let calm = located_eligible_node(&quiet, "calm", s1(), "src/calm.rs");
        apply_nodes(&storage, scope.clone(), vec![left.clone()]).await;
        apply_nodes(&storage, quiet_scope.clone(), vec![calm.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&left, 0)])
            .await
            .expect("seed the orphan-to-be");
        storage
            .apply_embedding_outcomes(&quiet_scope, vec![embedded_write(&calm, 1)])
            .await
            .expect("seed a live vector elsewhere");

        // What an older build's write left: the node closed, its vector open.
        let c2 = Snapshot::committed(2).expect("c2");
        in_write_tx(&storage, Staged::Keep, {
            let (scope, id) = (scope.clone(), left.core.id.clone());
            move |tx| close_node_raw(tx, &scope, &id, c2.value())
        })
        .await;
        let before = storage
            .artifact_mutation_epoch(&artifact)
            .await
            .expect("epoch");
        let quiet_before = storage
            .artifact_mutation_epoch(&quiet)
            .await
            .expect("epoch");

        storage.ensure_schema().await.expect("open, retiring one");
        assert_eq!(
            embedding_windows(&storage, &scope, &left.core.id).await,
            vec![(s1().value(), Some(c2.value()))],
            "the open retired the orphan"
        );
        let after = storage
            .artifact_mutation_epoch(&artifact)
            .await
            .expect("epoch");
        assert_eq!(after, before + 1, "one bump for the artifact that retired");
        assert_eq!(
            storage
                .artifact_mutation_epoch(&quiet)
                .await
                .expect("epoch"),
            quiet_before,
            "an artifact that retired nothing keeps its epoch"
        );

        storage.ensure_schema().await.expect("open, retiring none");
        assert_eq!(
            storage
                .artifact_mutation_epoch(&artifact)
                .await
                .expect("epoch"),
            after,
            "an open that retires nothing does not bump"
        );
    }

    /// A REOPENED identity is live at HEAD yet has ZERO open embedding rows once
    /// its stale prior generation retires, so it is ABSENT from recall until it
    /// is re-embedded. Serving generation-1 content under a live identity is the
    /// worse failure, so absence is the wanted consequence — asserted here so a
    /// change that makes such an identity silently reappear is caught.
    #[tokio::test]
    async fn a_reopened_identity_leaves_head_recall_until_it_is_re_embedded() {
        let layout = crate::window::Layout::NullOpen;
        let artifact =
            ArtifactRef::new("github.com/hylla-io/sweep-reopened-recall", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let reopen = Snapshot::committed(2).expect("committed(2)");

        let swept = in_write_tx(&storage, Staged::Keep, {
            let (scope, sound) = (scope.clone(), sound.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                close_node_raw(tx, &scope, &sound, reopen.value());
                insert_open_node_raw(tx, &scope, &sound, reopen.value());
                sweep_orphan_embedding_windows(
                    tx,
                    layout,
                    sk,
                    aid,
                    br,
                    std::slice::from_ref(&sound),
                )
                .expect("a bounded prior generation is this sweep's work")
            }
        })
        .await;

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
        let layout = crate::window::Layout::NullOpen;
        let artifact = ArtifactRef::new("github.com/hylla-io/sweep-drift", "main").unwrap();
        let storage = store_with_no_orphan_embeddings(&artifact).await;
        let scope = Scope::Artifact(artifact.clone());
        let sound = NodeIdBuilder::new(&artifact).segment("sound").build();
        let marker = NodeIdBuilder::new(&artifact).segment("marker").build();

        let error = in_write_tx(&storage, Staged::Discard, {
            let (scope, sound, marker) = (scope.clone(), sound.clone(), marker.clone());
            move |tx| {
                let (sk, aid, br) = scope_columns(&scope);
                insert_marker(tx, &scope, &marker);
                close_node_raw(tx, &scope, &sound, s1().value() - 1);
                sweep_orphan_embedding_windows(
                    tx,
                    layout,
                    sk,
                    aid,
                    br,
                    std::slice::from_ref(&sound),
                )
                .expect_err("an embedding open after its node close must fail loud")
            }
        })
        .await;

        assert!(
            matches!(&error, SqliteError::CasDrift { id, cause: CasDriftCause::CorruptHistory, detail }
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
            expected_snapshot_start: node.version.snapshot_start,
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
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
    ) -> Vec<(String, i64, Option<i64>)> {
        let (scope_kind, artifact_id, branch) = scope_columns(scope);
        let mut rows = storage
            .conn
            .query(
                "SELECT facet, snapshot_start, snapshot_end FROM node_embeddings
                 WHERE scope_kind = ?1 AND artifact_id = ?2 AND branch = ?3 AND node_id = ?4
                 ORDER BY facet, snapshot_start",
                (scope_kind, artifact_id, branch, id.as_str()),
            )
            .await
            .expect("facet windows");
        let mut windows = Vec::new();
        while let Some(row) = rows.next().await.expect("facet window row") {
            windows.push((
                row.get(0).expect("facet"),
                row.get(1).expect("version_start"),
                end_from_stored(row.get(2).expect("version_end")),
            ));
        }
        windows
    }

    async fn nearest(storage: &SqliteStorage, scope: &Scope, query: &[f32]) -> Vec<SearchHit> {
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
    async fn seed_projection_pair(storage: &SqliteStorage) -> (Scope, Scope) {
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

    /// A lock file or package row that still holds a vector, as an older
    /// build's store may, is left out inside the statement, before its
    /// `LIMIT`: the nearest rows that remain fill the page.
    #[tokio::test]
    async fn a_lock_file_or_package_vector_never_takes_a_place_in_the_top_k() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/lock-graph-vectors", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let at = Snapshot::committed(1).expect("committed");
        let shaped = |segment: &str, kind: &str| {
            let mut node = hylla_test_support::fixtures::make_node(&artifact, segment, at.value());
            node.core.kind = kind.into();
            node
        };
        let nodes = vec![
            shaped("Cargo.lock", "build.Lockfile.Cargo"),
            shaped("deps-package/cargo/serde@1.0.0", "deps.Package.cargo"),
            shaped("near.rs", "code.Function"),
            shaped("nearer.rs", "code.Function"),
        ];
        apply_nodes(&storage, scope.clone(), nodes.clone()).await;
        let leaning = |lean: f32| {
            let mut embedding = axis(0);
            embedding[1] = lean;
            embedding
        };
        let planted = [
            (&nodes[0], EmbeddingFacet::Content, axis(0)),
            (&nodes[1], EmbeddingFacet::Summary, axis(0)),
            (&nodes[2], EmbeddingFacet::Content, leaning(0.5)),
            (&nodes[3], EmbeddingFacet::Content, leaning(0.1)),
        ];
        for (node, facet, embedding) in planted {
            storage
                .upsert_node_embedding_facet(&scope, &node.core.id, facet, at, &embedding)
                .await
                .expect("plant a vector");
        }

        for scoped in [Some(&scope), None] {
            let hits = storage
                .top_k_in(
                    &axis(0),
                    NonZeroU32::new(2).expect("2"),
                    scoped,
                    VectorSearchMode::Exact,
                )
                .await
                .expect("exact search");
            assert_eq!(
                hits.iter()
                    .map(|hit| hit.name.to_string())
                    .collect::<Vec<_>>(),
                vec!["nearer.rs".to_owned(), "near.rs".to_owned()],
                "scoped={}",
                scoped.is_some()
            );
        }
    }

    /// An open vector whose node has no open row is a broken store: the search
    /// refuses it by name rather than returning a hit with no kind or dropping
    /// it from the result.
    #[tokio::test]
    async fn an_open_vector_without_an_open_node_row_fails_loud() {
        let storage = store().await;
        let orphan = EmbeddingRow::new(
            ScopeKey::raw("artifact", "github.com/hylla-io/orphan", "main"),
            "github.com/hylla-io/orphan@main/ghost",
            "content",
            blob_literal_bytes(AXIS_0_BLOB),
            Window::open(1),
        );
        storage
            .conn
            .with_conn_once(move |conn| Ok(orphan.insert(conn)?))
            .await
            .expect("seed an orphan vector");
        let k = NonZeroU32::new(4).expect("4");
        let error = storage
            .top_k_in(&axis(0), k, None, VectorSearchMode::Exact)
            .await
            .expect_err("an orphan vector must fail loud");
        let cause = std::error::Error::source(&error)
            .and_then(|src| src.downcast_ref::<SqliteError>())
            .unwrap_or_else(|| panic!("typed cause, got {error:?}"));
        assert!(
            matches!(cause, SqliteError::CorruptRow(detail)
                if detail.contains("github.com/hylla-io/orphan@main/ghost")),
            "{cause:?}"
        );
    }

    /// A stored vector the distance function cannot read stops the search with
    /// the function's own refusal; it is never scored NULL and returned as a
    /// poor match. The table's CHECK keeps such a row out, so the row is
    /// planted with the CHECK switched off — the state a file edited outside
    /// this adapter could be in.
    #[tokio::test]
    async fn a_stored_vector_of_another_width_stops_the_search() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/vector-ragged", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("short").build();
        seed_node(&storage, &scope, &id).await;
        let (sk, aid, br) = scope_columns(&scope);
        storage
            .conn
            .execute_batch("PRAGMA ignore_check_constraints = ON")
            .await
            .expect("switch the CHECK off");
        storage
            .conn
            .execute(
                "INSERT INTO node_embeddings
                    (scope_kind, artifact_id, branch, node_id, facet, embedding, snapshot_start)
                 VALUES (?1, ?2, ?3, ?4, 'content', zeroblob(28), ?5)",
                (sk, aid, br, id.as_str(), s1().value()),
            )
            .await
            .expect("plant a seven-component vector");
        storage
            .conn
            .execute_batch("PRAGMA ignore_check_constraints = OFF")
            .await
            .expect("switch the CHECK back on");

        let error = storage
            .top_k(&axis(0), NonZeroU32::new(4).expect("4"), Some(&scope))
            .await
            .expect_err("a malformed stored vector must stop the search");
        let cause = std::error::Error::source(&error)
            .and_then(|src| src.downcast_ref::<SqliteError>())
            .unwrap_or_else(|| panic!("typed cause, got {error:?}"));
        assert!(
            matches!(cause, SqliteError::Backend(_)),
            "the statement itself must fail: {cause:?}"
        );
        // SQLite carries a function's failure as text only.
        let refusal = crate::distance::CosDistanceError::WidthMismatch { left: 7, right: 8 };
        assert!(
            cause.to_string().contains(&refusal.to_string()),
            "{cause} does not carry {refusal}"
        );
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
            matches!(&error, SqliteError::CasDrift { id, cause: CasDriftCause::MalformedIntent, detail }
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
            matches!(&error, SqliteError::CasDrift { id, cause: CasDriftCause::MalformedIntent, detail }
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL,
                     artifact_id TEXT NOT NULL,
                     branch TEXT NOT NULL,
                     node_id TEXT NOT NULL,
                     {EMBEDDING_COLUMN_8},
                     snapshot_start INTEGER NOT NULL,
                     snapshot_end INTEGER,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
                 );
                 INSERT INTO node_embeddings VALUES
                     ('artifact', 'github.com/hylla-io/pre-facet', 'main',
                      'github.com/hylla-io/pre-facet@main/a', {AXIS_0_BLOB}, 7, 9),
                     ('artifact', 'github.com/hylla-io/pre-facet', 'main',
                      'github.com/hylla-io/pre-facet@main/a', {AXIS_1_BLOB}, 9, NULL);"
            ))
            .await
            .expect("seed a pre-facet table");
        crate::schema::stamp_seeded_shape_current(&storage).await;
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
                    (scope_kind, artifact_id, branch, node_id, embedding, snapshot_start)
                 VALUES ('artifact', 'x', 'main', 'x@main/y', X'0000803F00000000000000000000000000000000000000000000000000000000', 1)",
                (),
            )
            .await;
        assert!(
            error.is_err(),
            "a row without a facet is refused, never defaulted"
        );
    }

    /// `(rowid, snapshot_start, snapshot_end, uuid)` of every embedding row, by
    /// rowid; `uuid` is `None` while the table has no such column.
    async fn embedding_rows(
        storage: &SqliteStorage,
    ) -> Vec<(i64, i64, Option<i64>, Option<String>)> {
        let has_uuid = storage
            .conn
            .with_conn(|conn| {
                Ok::<_, SqliteError>(
                    embedding_table_columns(conn)?
                        .iter()
                        .any(|(name, _)| name == "uuid"),
                )
            })
            .await
            .expect("columns");
        let uuid = if has_uuid { "uuid" } else { "NULL" };
        let mut rows = storage
            .conn
            .query(
                &format!(
                    "SELECT rowid, snapshot_start, snapshot_end, {uuid} FROM node_embeddings
                     ORDER BY rowid"
                ),
                (),
            )
            .await
            .expect("embedding rows");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push((
                row.get(0).expect("rowid"),
                row.get(1).expect("start"),
                row.get(2).expect("end"),
                row.get(3).expect("uuid"),
            ));
        }
        out
    }

    /// The faceted table exactly as it stood before embedding rows carried a
    /// uuid, with two windows of one node and a rowid gap, in a file stamped
    /// current whose `snapshots` table dates both windows' snapshots, as every
    /// file at the current stamp does.
    async fn seed_pre_uuid_faceted_table(storage: &SqliteStorage) {
        storage
            .conn
            .execute_batch(&format!(
                "CREATE TABLE node_embeddings (
                     scope_kind TEXT NOT NULL,
                     artifact_id TEXT NOT NULL,
                     branch TEXT NOT NULL,
                     node_id TEXT NOT NULL,
                     facet TEXT NOT NULL CHECK (facet IN ('content', 'summary')),
                     {EMBEDDING_COLUMN_8},
                     snapshot_start INTEGER NOT NULL,
                     snapshot_end INTEGER,
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id, facet, snapshot_start)
                 );
                 INSERT INTO node_embeddings
                     (rowid, scope_kind, artifact_id, branch, node_id, facet, embedding,
                      snapshot_start, snapshot_end)
                 VALUES
                     (1, 'artifact', 'github.com/hylla-io/pre-uuid', 'main',
                      'github.com/hylla-io/pre-uuid@main/a', 'content', {AXIS_0_BLOB},
                      1000000, 2000000),
                     (5, 'artifact', 'github.com/hylla-io/pre-uuid', 'main',
                      'github.com/hylla-io/pre-uuid@main/a', 'content', {AXIS_1_BLOB},
                      2000000, NULL);
                 CREATE TABLE snapshots (
                     scope_kind TEXT NOT NULL,
                     artifact_id TEXT NOT NULL,
                     branch TEXT NOT NULL,
                     snapshot INTEGER NOT NULL,
                     created_at TEXT NOT NULL CHECK (length(created_at) = 24),
                     backfilled INTEGER NOT NULL DEFAULT 0 CHECK (backfilled IN (0, 1)),
                     uuid TEXT NOT NULL UNIQUE {uuid_default},
                     PRIMARY KEY (scope_kind, artifact_id, branch, snapshot)
                 );
                 INSERT INTO snapshots
                     (scope_kind, artifact_id, branch, snapshot, created_at, backfilled)
                 VALUES
                     ('artifact', 'github.com/hylla-io/pre-uuid', 'main', 1000000,
                      '2026-10-09T23:12:39.503Z', 1),
                     ('artifact', 'github.com/hylla-io/pre-uuid', 'main', 2000000,
                      '2026-10-09T23:12:39.503Z', 1);",
                uuid_default = hylla_sqlite::uuid_v4_default!(),
            ))
            .await
            .expect("seed a pre-uuid faceted table");
        crate::schema::stamp_seeded_shape_current(storage).await;
    }

    /// A table from before embedding rows carried a uuid gains one per row,
    /// once, keeping every rowid, window and its dating triggers, whether the
    /// handle opening it is configured or not; each uuid then finds its row's
    /// dated window.
    #[tokio::test]
    async fn a_pre_uuid_embedding_table_gains_a_uuid_per_row_once() {
        for configured in [true, false] {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("hylla.db");
            let storage = SqliteStorage::open_local(&path).await.expect("open");
            seed_pre_uuid_faceted_table(&storage).await;
            let before = embedding_rows(&storage).await;
            assert!(before.iter().all(|(.., uuid)| uuid.is_none()));
            if configured {
                storage
                    .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("dim"))
                    .expect("configure");
            }

            storage.ensure_schema().await.expect("upgrade");

            let after = embedding_rows(&storage).await;
            assert_eq!(after.len(), 2, "configured={configured}");
            for ((rowid, start, end, _), (new_rowid, new_start, new_end, uuid)) in
                before.iter().zip(&after)
            {
                assert_eq!((rowid, start, end), (new_rowid, new_start, new_end));
                assert_eq!(uuid.as_deref().map(str::len), Some(36), "row {rowid}");
            }
            assert_ne!(after[0].3, after[1].3, "each version row its own uuid");
            let triggers: i64 = storage
                .conn
                .query(
                    "SELECT count(*) FROM sqlite_master
                     WHERE type = 'trigger' AND tbl_name = 'node_embeddings'
                       AND name LIKE 'node_embeddings_snapshot_%'",
                    (),
                )
                .await
                .expect("trigger count")
                .next()
                .await
                .expect("row")
                .expect("one row")
                .get(0)
                .expect("count");
            assert_eq!(
                triggers, 2,
                "the dating triggers stand on the rebuilt table"
            );
            for (_, start, end, uuid) in &after {
                let times = storage
                    .row_window_times(uuid.as_deref().expect("uuid"))
                    .await
                    .expect("read")
                    .expect("an embedding uuid is found");
                assert_eq!(times.kind, hylla_storage::VersionedRowKind::Embedding);
                assert_eq!(times.start.snapshot.value(), *start);
                assert_eq!(times.end.map(|t| t.snapshot.value()), *end);
            }

            drop(storage);
            let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
            reopened.ensure_schema().await.expect("reopen is a no-op");
            assert_eq!(embedding_rows(&reopened).await, after, "uuids minted once");
        }
    }

    /// A fault after the old table is dropped rolls the uuid rebuild back
    /// whole, and the next open completes it.
    #[tokio::test]
    async fn the_embedding_uuid_rebuild_survives_a_fault_mid_rebuild() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        {
            let storage = SqliteStorage::open_local(&path).await.expect("open");
            seed_pre_uuid_faceted_table(&storage).await;
            storage
                .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("dim"))
                .expect("configure");
            // RENAME re-parses every view, so one naming a missing table fails
            // the rebuild after DROP TABLE has already run.
            storage
                .conn
                .execute(
                    "CREATE VIEW rebuild_fault AS SELECT * FROM no_such_table",
                    (),
                )
                .await
                .expect("plant fault");
            let before = embedding_rows(&storage).await;
            let err = storage
                .ensure_schema()
                .await
                .expect_err("planted fault must fail the rebuild");
            assert!(err.to_string().contains("rebuild_fault"), "{err:?}");
            assert_eq!(embedding_rows(&storage).await, before, "rows untouched");
            storage
                .conn
                .execute("DROP VIEW rebuild_fault", ())
                .await
                .expect("clear fault");
        }
        let storage = SqliteStorage::open_local(&path).await.expect("reopen");
        storage
            .configure_embedding_dim(NonZeroU32::new(TEST_DIM as u32).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("next open completes");
        assert!(
            embedding_rows(&storage)
                .await
                .iter()
                .all(|(.., uuid)| uuid.is_some())
        );
    }

    /// A forward re-embed opens a new row with its own uuid while the closed
    /// row keeps its own; an in-place re-embed of the same window keeps it.
    #[tokio::test]
    async fn a_new_embedding_window_takes_a_new_uuid_and_an_in_place_re_embed_keeps_it() {
        let storage = store().await;
        let artifact = ArtifactRef::new("github.com/hylla-io/embedding-uuid", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let (c1, c2) = (
            Snapshot::committed(1).expect("c1"),
            Snapshot::committed(2).expect("c2"),
        );
        let first = located_eligible_node(&artifact, "a", c1, "src/a.rs");
        apply_nodes(&storage, scope.clone(), vec![first.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&first, 0)])
            .await
            .expect("first embedding");
        let opened = embedding_rows(&storage).await;
        assert_eq!(opened.len(), 1);

        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&first, 1)])
            .await
            .expect("in-place re-embed");
        assert_eq!(
            embedding_rows(&storage).await,
            opened,
            "same window, same row, same uuid"
        );

        let second = located_eligible_node(&artifact, "a", c2, "src/a.rs");
        apply_nodes(&storage, scope.clone(), vec![second.clone()]).await;
        storage
            .apply_embedding_outcomes(&scope, vec![embedded_write(&second, 2)])
            .await
            .expect("forward re-embed");
        let rows = embedding_rows(&storage).await;
        assert_eq!(
            rows.iter()
                .map(|(_, start, end, _)| (*start, *end))
                .collect::<Vec<_>>(),
            [(c1.value(), Some(c2.value())), (c2.value(), None)]
        );
        assert_eq!(rows[0].3, opened[0].3, "the closed row keeps its uuid");
        assert!(rows[1].3.is_some());
        assert_ne!(rows[1].3, rows[0].3, "the new window its own uuid");
    }
}
