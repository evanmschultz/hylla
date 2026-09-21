//! Schema DDL for the embedded libsql adapter.
//!
//! Four tables carry the write side: `artifacts` (bookkeeping, keyed by the
//! identity-triple foundation key), `nodes`, `edges`, and `snapshot_versions`
//! (the write-once snapshot↔release-identity mapping, SPEC §3.1.2.2 / F4
//! ruling — keyed by `(artifact_id, branch, snapshot)`, nullable
//! `version`/`scheme`/`label`/`git_hash` (`scheme` = the DL-25 release-encoding
//! discriminator, NULL-paired with `version`); served by [`crate::mapping`]).
//! Both graph
//! tables are keyed by `(scope_kind, artifact_id,
//! branch, <identity columns>, version_start)` — the composite primary key
//! that lets [`crate::apply`]'s window-closing upsert coexist with a real
//! history row: closing a window only ever touches `version_end` on the
//! prior row, it never deletes it, so a second `apply()` for the same
//! identity leaves BOTH rows physically present (SPEC "real time-travel"
//! ruling, `docs/archive/RUST_REWRITE_LESSONS.md` §6.4).
//!
//! `file_path` is denormalized onto `nodes` (pulled out of the node's
//! optional [`hylla_model::Locator`] when present) purely so
//! `ChangeSet::evict_file_paths` can select "every currently-open node under
//! this path" without joining back through the JSON locator column.
//!
//! `enrichment_status`/`review_due`/`review_pass` are likewise projections of
//! the node's [`hylla_model::Enrichment`] record, promoted out of the
//! `enrichment_json` blob into real columns so enrichment state is queryable
//! at the storage layer (`WHERE enrichment_status = ?`) — making
//! `hylla_model::enrichment`'s "no opaque JSON blobs for queryable state"
//! rule TRUE rather than aspirational. `enrichment_json` stays the lossless
//! source of truth that [`crate::reads::row_to_node`] hydrates from; the
//! promoted columns are a redundant filter/index surface only, written from
//! the SAME record on every upsert so they can never drift.
//!
//! Two further tables carry the veracity side-store (INV-117's poisoning
//! defense: DOI-keyed external facts only; served by
//! [`crate::external_facts`]): `external_facts` (append-only DOI-keyed evidence
//! `veracity` is derived FROM) and `doi_nodes` (the DOI↔node binding). Both are
//! DELIBERATELY outside the graph write path — never touched by
//! [`crate::apply`]/`ChangeSet` (the ONLY `nodes`/`edges` write unit), exactly
//! like the non-versioned activation side-table — so a fact fetch or a `--doi`
//! bind never mints a graph snapshot.
//!
//! A third such side-table, `activation` (INV-118's third axis, served
//! by [`crate::activation`]), holds the NON-VERSIONED usage signal
//! (`usage_count`, `last_used_snapshot`) UPSERTed in place — likewise never
//! through `apply()`, so a reinforce mints no snapshot and leaves temporal
//! reads byte-identical.

use std::collections::BTreeSet;

use crate::{LibsqlError, LibsqlStorage};

/// The full schema DDL, run as one `execute_batch` call so table + index
/// creation is atomic with respect to any concurrent reader (SQLite/libsql
/// runs `execute_batch` as an implicit transaction).
const SCHEMA_SQL: &str = r#"
CREATE TABLE IF NOT EXISTS artifacts (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    display_name TEXT NOT NULL,
    latest_version INTEGER NOT NULL,
    PRIMARY KEY (artifact_id, branch)
);

-- Monotonic durable ABA token for every artifact-scoped mutation. Absence is
-- epoch zero; rows are created only by the first successful mutation.
CREATE TABLE IF NOT EXISTS artifact_mutation_epochs (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    epoch INTEGER NOT NULL CHECK (epoch >= 0),
    PRIMARY KEY (artifact_id, branch)
);

CREATE TABLE IF NOT EXISTS nodes (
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
    enrichment_status TEXT,
    review_due INTEGER,
    review_pass INTEGER,
    content TEXT,
    veracity REAL,
    embedding_rejected INTEGER NOT NULL DEFAULT 0,
    external_calls_json TEXT,
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
);

CREATE INDEX IF NOT EXISTS idx_nodes_identity
    ON nodes (scope_kind, artifact_id, branch, node_id);

CREATE INDEX IF NOT EXISTS idx_nodes_open_by_file
    ON nodes (scope_kind, artifact_id, branch, file_path)
    WHERE version_end IS NULL;

CREATE TABLE IF NOT EXISTS edges (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    from_id TEXT NOT NULL,
    to_id TEXT NOT NULL,
    edge_family TEXT NOT NULL,
    relation_kind TEXT NOT NULL DEFAULT '',
    algo_provenance TEXT NOT NULL,
    confidence REAL NOT NULL,
    confidence_tier TEXT NOT NULL,
    veracity REAL,
    version_start INTEGER NOT NULL,
    version_end INTEGER,
    span_ordinal INTEGER,
    span_start INTEGER,
    span_end INTEGER,
    CHECK ((span_ordinal IS NULL) = (span_start IS NULL) AND (span_start IS NULL) = (span_end IS NULL)),
    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, version_start)
);

CREATE INDEX IF NOT EXISTS idx_edges_identity
    ON edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind);

-- Open-edge lookup by `to_id` (F-D1 MIN-2): eviction's incident-edge close
-- (crate::apply::close_incident_edges) probes per retired node on BOTH endpoints.
-- The `from_id` side rides idx_edges_identity's leading columns; the `to_id` side
-- had no index, forcing a full-scope open-edge scan under the write lock. This
-- partial index (open rows only) serves the indexed per-node `to_id` lookup.
CREATE INDEX IF NOT EXISTS idx_edges_open_by_to
    ON edges (scope_kind, artifact_id, branch, to_id)
    WHERE version_end IS NULL;

CREATE TABLE IF NOT EXISTS snapshot_versions (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    snapshot INTEGER NOT NULL,
    version INTEGER,
    scheme TEXT,
    label TEXT,
    git_hash TEXT,
    PRIMARY KEY (artifact_id, branch, snapshot)
);

-- INJECTIVE hash->ordinal INVARIANT (structural backstop, DL-82(3); sol
-- BLOCKER): a git commit hash maps to AT MOST ONE committed snapshot per
-- (artifact, branch). The `record_snapshot_version` + `promote_working` doors
-- each pre-read for a duplicate hash and return a typed `DuplicateGitHash`, but
-- a partial UNIQUE INDEX makes the invariant hold BY CONSTRUCTION — closing the
-- pre-read->insert race and any FUTURE write door that forgets the pre-read.
-- Partial (`WHERE git_hash IS NOT NULL`) so the many hashless mode-2 / no-release
-- mapping rows are unconstrained (multiple NULLs are always distinct here). On a
-- pre-existing db already carrying duplicate hashes (from before the doors were
-- guarded), CREATE UNIQUE INDEX fails LOUD in `ensure_schema` — the intended
-- fail-loud-over-existing-dups migration signal, never a silent accept.
CREATE UNIQUE INDEX IF NOT EXISTS idx_snapshot_versions_git_hash
    ON snapshot_versions (artifact_id, branch, git_hash)
    WHERE git_hash IS NOT NULL;

CREATE TABLE IF NOT EXISTS external_facts (
    rowid INTEGER PRIMARY KEY,
    doi TEXT NOT NULL,
    fact_kind TEXT NOT NULL,
    source TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    retrieved_at INTEGER NOT NULL
);

CREATE INDEX IF NOT EXISTS idx_external_facts_doi
    ON external_facts (doi, retrieved_at, rowid);

CREATE TABLE IF NOT EXISTS doi_nodes (
    doi TEXT NOT NULL,
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    PRIMARY KEY (doi, scope_kind, artifact_id, branch, node_id)
);

CREATE INDEX IF NOT EXISTS idx_doi_nodes_doi ON doi_nodes (doi);

CREATE TABLE IF NOT EXISTS activation (
    node_id TEXT PRIMARY KEY,
    usage_count INTEGER NOT NULL,
    last_used_snapshot INTEGER NOT NULL
);

-- One retained durable ingest checkpoint per artifact/branch. Absence is the
-- implicit pre-apply state: candidate structure, embeddings, reports, and the
-- `applied` row commit in one transaction; head + final receipt commit in the
-- second. There is deliberately no durable reservation/lease state.
CREATE TABLE IF NOT EXISTS ingest_checkpoints (
    artifact_id TEXT NOT NULL CHECK (length(artifact_id) > 0),
    branch TEXT NOT NULL CHECK (length(branch) > 0),

    candidate_snapshot INTEGER NOT NULL CHECK (
        candidate_snapshot >= 0
        AND candidate_snapshot % 1000000 = 0
    ),
    base_snapshot INTEGER CHECK (
        base_snapshot IS NULL
        OR (
            base_snapshot >= 0
            AND base_snapshot % 1000000 = 0
        )
    ),

    publication_mapping_present INTEGER NOT NULL DEFAULT 0 CHECK (
        publication_mapping_present IN (0, 1)
    ),
    publication_mapping_snapshot INTEGER,
    publication_mapping_version INTEGER,
    publication_mapping_scheme TEXT,
    publication_mapping_label TEXT,
    publication_mapping_git_hash TEXT,

    request_digest TEXT NOT NULL CHECK (
        length(request_digest) = 64
        AND request_digest NOT GLOB '*[^0-9a-f]*'
    ),
    write_digest TEXT NOT NULL CHECK (
        length(write_digest) = 64
        AND write_digest NOT GLOB '*[^0-9a-f]*'
    ),

    state TEXT NOT NULL CHECK (state IN ('applied', 'finalized')),
    payload_version INTEGER NOT NULL CHECK (payload_version >= 1),
    receipt_seed BLOB NOT NULL CHECK (length(receipt_seed) > 0),

    nodes_written INTEGER NOT NULL CHECK (nodes_written >= 0),
    edges_written INTEGER NOT NULL CHECK (edges_written >= 0),
    windows_closed INTEGER NOT NULL CHECK (windows_closed >= 0),
    files_evicted INTEGER NOT NULL CHECK (files_evicted >= 0),
    embeddings_written INTEGER NOT NULL CHECK (embeddings_written >= 0),
    embeddings_rejected_over_cap INTEGER NOT NULL CHECK (
        embeddings_rejected_over_cap >= 0
    ),

    result_receipt BLOB,

    PRIMARY KEY (artifact_id, branch),

    CHECK (
        base_snapshot IS NULL
        OR candidate_snapshot > base_snapshot
    ),
    -- NULL-SAFE BY CONSTRUCTION. SQLite accepts a CHECK that evaluates to NULL
    -- (only an explicit FALSE rejects), so every arm must resolve to TRUE/FALSE
    -- and never NULL. `=` / `>=` / `IN` against a NULL payload column yield
    -- NULL, which would make a violating row's OR-chain NULL and silently
    -- ACCEPTED. Each nullable comparand therefore carries an explicit
    -- `IS NOT NULL` guard FIRST: a NULL comparand makes that conjunct FALSE,
    -- and `FALSE AND NULL = FALSE`, so the arm collapses to FALSE instead of
    -- NULL. Do not "simplify" the guards away — they are the enforcement.
    CHECK (
        (
            publication_mapping_present = 0
            AND publication_mapping_snapshot IS NULL
            AND publication_mapping_version IS NULL
            AND publication_mapping_scheme IS NULL
            AND publication_mapping_label IS NULL
            AND publication_mapping_git_hash IS NULL
        )
        OR
        (
            publication_mapping_present = 1
            AND publication_mapping_snapshot IS NOT NULL
            AND publication_mapping_snapshot = candidate_snapshot
            AND publication_mapping_version IS NOT NULL
            AND publication_mapping_version >= 0
            AND publication_mapping_scheme IS NOT NULL
            AND publication_mapping_scheme IN ('semver_bitpack', 'git_ordinal')
        )
        OR
        (
            publication_mapping_present = 1
            AND publication_mapping_snapshot IS NOT NULL
            AND publication_mapping_snapshot = candidate_snapshot
            AND publication_mapping_version IS NULL
            AND publication_mapping_scheme IS NULL
        )
    ),
    CHECK (
        (state = 'applied' AND result_receipt IS NULL)
        OR
        (
            state = 'finalized'
            AND result_receipt IS NOT NULL
            AND length(result_receipt) > 0
        )
    )
);
"#;

/// The three promoted enrichment columns, `(name, sql_type, json_path)`,
/// added additively to a pre-existing `nodes` table by
/// [`LibsqlStorage::ensure_enrichment_columns`]. Kept in sync with the
/// `CREATE TABLE nodes` DDL above (fresh databases get them there directly).
/// `json_path` is the `json_extract` path into `enrichment_json` used to
/// backfill the column for rows written before it existed — it MUST mirror
/// [`crate::apply`]'s projection (`enrichment_status_str(e.status)` ⇒
/// `$.status`, `i64::from(e.review_due)` ⇒ `$.review_due`, `e.review_pass`
/// ⇒ `$.review_pass`) so a backfilled column byte-matches a freshly upserted
/// one (`Enrichment` has no struct-level `rename_all`; `EnrichmentStatus` is
/// `snake_case`, so `json_extract` yields the same `enriched`/`0`/`1` values).
const ENRICHMENT_COLUMNS: &[(&str, &str, &str)] = &[
    ("enrichment_status", "TEXT", "$.status"),
    ("review_due", "INTEGER", "$.review_due"),
    ("review_pass", "INTEGER", "$.review_pass"),
];

/// Durable optional publication intent added to legacy checkpoint tables.
///
/// `publication_mapping_present` is load-bearing: an explicit `Some` mapping
/// whose release/label/hash are all absent must remain distinct from `None`.
/// Legacy rows default to truthful absence; hydration rechecks the cross-column
/// invariants because SQLite cannot add a table-level CHECK via `ALTER TABLE`.
const INGEST_CHECKPOINT_PUBLICATION_COLUMNS: &[(&str, &str)] = &[
    (
        "publication_mapping_present",
        "INTEGER NOT NULL DEFAULT 0 CHECK (publication_mapping_present IN (0, 1))",
    ),
    ("publication_mapping_snapshot", "INTEGER"),
    ("publication_mapping_version", "INTEGER"),
    ("publication_mapping_scheme", "TEXT"),
    ("publication_mapping_label", "TEXT"),
    ("publication_mapping_git_hash", "TEXT"),
];

/// The `edges` columns placing a piece inside its container.
const EDGE_SPAN_COLUMNS: &[&str] = &["span_ordinal", "span_start", "span_end"];

/// Creates the indexes over the promoted `enrichment_status` and `review_due`
/// columns. Run AFTER [`LibsqlStorage::ensure_enrichment_columns`] — a database
/// created before those columns existed only grows them via `ALTER TABLE`, so
/// an index naming them cannot be part of the base `SCHEMA_SQL` batch or it
/// would reference a not-yet-added column on upgrade.
///
/// `review_due` earns an index because the refutation bubble writes it and the
/// ready feed filters on it (INV-029: a field Hylla filters on is an indexed
/// column).
const ENRICHMENT_INDEX_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_nodes_enrichment_status
    ON nodes (scope_kind, artifact_id, branch, enrichment_status);
CREATE INDEX IF NOT EXISTS idx_nodes_review_due
    ON nodes (scope_kind, artifact_id, branch, review_due);
"#;

impl LibsqlStorage {
    /// Idempotently creates every table/index/trigger this adapter needs —
    /// core (`artifacts`/`nodes`/`edges`), FTS5 keyword search (`nodes_fts` +
    /// its sync triggers, `crate::search`), and the vector index
    /// (`crate::vector`). Safe to call on an already-initialized database
    /// (every statement across all three is `IF NOT EXISTS`), and this is
    /// the ONE method any caller of this adapter should ever call: it is
    /// what [`hylla_storage::Storage::ensure_schema`]'s trait impl delegates
    /// to.
    ///
    /// Deliberately NOT split into "core schema only" here — an earlier
    /// version of this method created only the three base tables, leaving
    /// `nodes_fts`/the vector index uncreated for any caller that reached
    /// this inherent method directly (rather than through
    /// `<LibsqlStorage as Storage>::ensure_schema`, which additionally ran
    /// [`LibsqlStorage::ensure_search_schema`]/[`LibsqlStorage::ensure_vector_schema`]).
    /// Because Rust resolves `some_libsql_storage.ensure_schema()` to this
    /// inherent method in preference to the trait method of the same name
    /// (inherent methods always win method-resolution over trait methods,
    /// regardless of which traits are in scope), every such call site
    /// silently got a database with no `nodes_fts` table — `hylla_search`
    /// then failed with `no such table: nodes_fts` the first time anything
    /// tried to search a CLI-created database. Rather than trust every
    /// present and future call site to remember "always go through the
    /// trait", this method now performs the full DDL itself, making the two
    /// entry points equivalent and the historical footgun structurally
    /// impossible.
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] if any underlying `execute_batch`
    /// call fails (malformed SQL, IO failure).
    pub async fn ensure_schema(&self) -> Result<(), LibsqlError> {
        let _write_guard = self.lock_write().await;
        self.conn.execute_batch(SCHEMA_SQL).await?;
        self.ensure_enrichment_columns().await?;
        self.ensure_snapshot_version_scheme_column().await?;
        self.ensure_ingest_checkpoint_publication_columns().await?;
        self.ensure_veracity_columns().await?;
        self.ensure_edge_span_columns().await?;
        self.ensure_embedding_rejected_column().await?;
        self.ensure_external_calls_column().await?;
        self.conn.execute_batch(ENRICHMENT_INDEX_SQL).await?;
        self.ensure_search_schema_ungated().await?;
        self.ensure_vector_schema_ungated().await?;
        Ok(())
    }

    /// Additively grows a pre-existing `snapshot_versions` table with the
    /// `scheme` discriminator column (DL-25). Fresh databases already carry it
    /// from `CREATE TABLE snapshot_versions`; this only fires for a database
    /// shaped before the column existed (the `CREATE TABLE IF NOT EXISTS` in
    /// `SCHEMA_SQL` cannot add a column to an already-present table).
    ///
    /// TOUCHES ZERO ROWS on purpose: unlike the enrichment backfill, a stored
    /// `version` cannot be re-derived into a scheme (a bare `i64` is
    /// scheme-ambiguous by construction — that ambiguity is the whole reason the
    /// column exists). Existing `version`-bearing rows are LEFT with `scheme
    /// NULL` so [`crate::mapping`]'s hydration fails LOUD on them (F8), naming
    /// re-ingest — never a silent scheme guess. `version`-NULL rows already
    /// satisfy the pairing (both NULL) and read back fine.
    ///
    /// Idempotent: reads `pragma_table_info` first and only `ALTER TABLE ... ADD
    /// COLUMN` when `scheme` is genuinely absent (SQLite has no `ADD COLUMN IF
    /// NOT EXISTS`; re-adding is a hard error, so the presence check is
    /// load-bearing).
    ///
    /// # Errors
    /// [`LibsqlError::Backend`] if the `pragma_table_info` query or the
    /// `ALTER TABLE` fails.
    async fn ensure_snapshot_version_scheme_column(&self) -> Result<(), LibsqlError> {
        let mut present = false;
        let mut rows = self
            .conn
            .query(
                "SELECT name FROM pragma_table_info('snapshot_versions')",
                (),
            )
            .await?;
        while let Some(row) = rows.next().await? {
            if row.get::<String>(0)? == "scheme" {
                present = true;
                break;
            }
        }
        if !present {
            self.conn
                .execute("ALTER TABLE snapshot_versions ADD COLUMN scheme TEXT", ())
                .await?;
        }
        Ok(())
    }

    /// Additively grows a pre-publication-intent checkpoint table.
    ///
    /// Existing rows retain exact `None` behavior through the discriminator's
    /// `DEFAULT 0`; every payload column remains NULL. Fresh databases receive
    /// the stronger table-level pairing/domain CHECK from [`SCHEMA_SQL`].
    /// Hydration independently validates both shapes, so a permissive legacy or
    /// externally-created table can never coerce malformed intent into `None`.
    ///
    /// # Errors
    /// [`LibsqlError::Backend`] if schema inspection or an additive column
    /// migration fails.
    async fn ensure_ingest_checkpoint_publication_columns(&self) -> Result<(), LibsqlError> {
        for (column, definition) in INGEST_CHECKPOINT_PUBLICATION_COLUMNS {
            let mut present = false;
            let mut rows = self
                .conn
                .query(
                    "SELECT name FROM pragma_table_info('ingest_checkpoints')",
                    (),
                )
                .await?;
            while let Some(row) = rows.next().await? {
                if row.get::<String>(0)? == *column {
                    present = true;
                    break;
                }
            }
            if !present {
                self.conn
                    .execute(
                        &format!("ALTER TABLE ingest_checkpoints ADD COLUMN {column} {definition}"),
                        (),
                    )
                    .await?;
            }
        }
        Ok(())
    }

    /// Additively grows a pre-existing `nodes` AND `edges` table with the
    /// nullable `veracity REAL` column (weighted-graph ruling; DL-33 OQ1/OQ2).
    /// Fresh databases already carry it from `CREATE TABLE`; this only fires on
    /// a database shaped before the column existed.
    ///
    /// TOUCHES ZERO ROWS on purpose: `NULL` IS the truthful legacy value —
    /// a pre-veracity row asserted NO external fact, and `row_to_node`/
    /// `row_to_edge` hydrate `NULL` → `None`. Backfilling any number (e.g.
    /// `1.0`) would fabricate a measurement, exactly what OQ1 forbids — so,
    /// unlike the enrichment backfill, there is no `UPDATE`.
    ///
    /// Idempotent per table: reads `pragma_table_info` first and only
    /// `ALTER TABLE ... ADD COLUMN` when `veracity` is genuinely absent (SQLite
    /// has no `ADD COLUMN IF NOT EXISTS`; re-adding is a hard error, so the
    /// presence check is load-bearing), mirroring
    /// [`Self::ensure_snapshot_version_scheme_column`].
    ///
    /// # Errors
    /// [`LibsqlError::Backend`] if a `pragma_table_info` query or an
    /// `ALTER TABLE` fails.
    async fn ensure_veracity_columns(&self) -> Result<(), LibsqlError> {
        for table in ["nodes", "edges"] {
            let mut present = false;
            let mut rows = self
                .conn
                .query(
                    &format!("SELECT name FROM pragma_table_info('{table}')"),
                    (),
                )
                .await?;
            while let Some(row) = rows.next().await? {
                if row.get::<String>(0)? == "veracity" {
                    present = true;
                    break;
                }
            }
            if !present {
                self.conn
                    .execute(&format!("ALTER TABLE {table} ADD COLUMN veracity REAL"), ())
                    .await?;
            }
        }
        Ok(())
    }

    /// Additively grows a pre-existing `edges` table with the nullable
    /// `span_ordinal` / `span_start` / `span_end` columns. Touches zero rows:
    /// a legacy edge placed no piece, and NULL is exactly that. The fresh
    /// table's all-or-none CHECK cannot be added by `ALTER TABLE`, so
    /// `row_to_edge` refuses a partial triple on read instead.
    ///
    /// # Errors
    /// [`LibsqlError::Backend`] if a `pragma_table_info` query or an
    /// `ALTER TABLE` fails.
    async fn ensure_edge_span_columns(&self) -> Result<(), LibsqlError> {
        let mut present = BTreeSet::new();
        let mut rows = self
            .conn
            .query("SELECT name FROM pragma_table_info('edges')", ())
            .await?;
        while let Some(row) = rows.next().await? {
            present.insert(row.get::<String>(0)?);
        }
        for column in EDGE_SPAN_COLUMNS {
            if !present.contains(*column) {
                self.conn
                    .execute(
                        &format!("ALTER TABLE edges ADD COLUMN {column} INTEGER"),
                        (),
                    )
                    .await?;
            }
        }
        Ok(())
    }

    /// Additively grows a pre-existing `nodes` table with the
    /// `embedding_rejected INTEGER NOT NULL DEFAULT 0` column (E4C-0, SPEC
    /// §1.1.17 / §6.3.2 — the queryable "over-cap embed rejected" flag). Fresh
    /// databases already carry it from `CREATE TABLE nodes`; this only fires on
    /// a database shaped before the column existed.
    ///
    /// TOUCHES ZERO ROWS on purpose: `0` (=`false`) IS the truthful legacy
    /// value — a pre-flag row was never over-cap-rejected (it was embedded or
    /// not yet embed-attempted), so `NOT NULL DEFAULT 0` backfills every
    /// existing row to `false` with no `UPDATE`, mirroring `NodeCore::default`.
    /// A LATER embed pass flips it per node; fabricating `1` here would falsely
    /// mark legacy nodes rejected. The `DEFAULT 0` is load-bearing: SQLite's
    /// `ALTER TABLE ... ADD COLUMN` requires a default for a `NOT NULL` column
    /// (it cannot leave existing rows NULL).
    ///
    /// Idempotent: reads `pragma_table_info('nodes')` first and only
    /// `ALTER TABLE ... ADD COLUMN` when `embedding_rejected` is genuinely
    /// absent (SQLite has no `ADD COLUMN IF NOT EXISTS`; re-adding is a hard
    /// error, so the presence check is load-bearing), mirroring
    /// [`Self::ensure_veracity_columns`].
    ///
    /// # Errors
    /// [`LibsqlError::Backend`] if the `pragma_table_info` query or the
    /// `ALTER TABLE` fails.
    async fn ensure_embedding_rejected_column(&self) -> Result<(), LibsqlError> {
        let mut present = false;
        let mut rows = self
            .conn
            .query("SELECT name FROM pragma_table_info('nodes')", ())
            .await?;
        while let Some(row) = rows.next().await? {
            if row.get::<String>(0)? == "embedding_rejected" {
                present = true;
                break;
            }
        }
        if !present {
            self.conn
                .execute(
                    "ALTER TABLE nodes ADD COLUMN embedding_rejected INTEGER NOT NULL DEFAULT 0",
                    (),
                )
                .await?;
        }
        Ok(())
    }

    /// Additively grows a pre-existing `nodes` table with the nullable
    /// `external_calls_json` column. Touches no row: NULL reads back as no
    /// external call, which is what every row written before the column
    /// recorded.
    ///
    /// # Errors
    /// [`LibsqlError::Backend`] if the `pragma_table_info` query or the
    /// `ALTER TABLE` fails.
    async fn ensure_external_calls_column(&self) -> Result<(), LibsqlError> {
        let mut rows = self
            .conn
            .query("SELECT name FROM pragma_table_info('nodes')", ())
            .await?;
        while let Some(row) = rows.next().await? {
            if row.get::<String>(0)? == "external_calls_json" {
                return Ok(());
            }
        }
        self.conn
            .execute("ALTER TABLE nodes ADD COLUMN external_calls_json TEXT", ())
            .await?;
        Ok(())
    }

    /// Additively grows a pre-existing `nodes` table with the promoted
    /// enrichment columns ([`ENRICHMENT_COLUMNS`]) AND backfills each freshly
    /// added column from the lossless `enrichment_json` blob. Fresh databases
    /// already carry the columns from `CREATE TABLE nodes`; this only fires
    /// for a database opened before the columns existed. Idempotent: it reads
    /// `pragma_table_info('nodes')` first and only `ALTER TABLE ... ADD
    /// COLUMN`s a column that is genuinely absent (SQLite has no
    /// `ADD COLUMN IF NOT EXISTS`, and re-adding an existing column is a hard
    /// error, so the presence check is load-bearing, not a micro-optimization).
    ///
    /// **Backfill is load-bearing, not cosmetic (U3):** a just-added column is
    /// `NULL` on every pre-existing row, so `WHERE enrichment_status = ?`
    /// would forever miss blob-enriched rows written before the upgrade
    /// (historical rows never re-upsert at the same `version_start`, so the
    /// drift is permanent, not self-healing) — silently returning wrong filter
    /// results and falsifying the schema doc's "can never drift" claim. Each
    /// added column is therefore backfilled via `json_extract(enrichment_json,
    /// <path>)`, mirroring [`crate::apply`]'s projection exactly (see
    /// [`ENRICHMENT_COLUMNS`]). Only ADDED columns are backfilled — a column
    /// that already existed carries live upsert-written values that must not be
    /// clobbered.
    ///
    /// # Errors
    /// Returns [`LibsqlError::Backend`] if the `pragma_table_info` query, any
    /// `ALTER TABLE`, or the backfill `UPDATE` fails.
    async fn ensure_enrichment_columns(&self) -> Result<(), LibsqlError> {
        let mut existing = std::collections::HashSet::new();
        let mut rows = self
            .conn
            .query("SELECT name FROM pragma_table_info('nodes')", ())
            .await?;
        while let Some(row) = rows.next().await? {
            existing.insert(row.get::<String>(0)?);
        }
        let mut added: Vec<(&str, &str)> = Vec::new();
        for (name, sql_type, json_path) in ENRICHMENT_COLUMNS {
            if !existing.contains(*name) {
                self.conn
                    .execute(
                        &format!("ALTER TABLE nodes ADD COLUMN {name} {sql_type}"),
                        (),
                    )
                    .await?;
                added.push((name, json_path));
            }
        }
        if !added.is_empty() {
            // Backfill the newly-added columns from the blob source of truth
            // for every row that carries an `enrichment_json` — one UPDATE,
            // scoped to the columns this call actually added.
            let set_clause = added
                .iter()
                .map(|(name, path)| format!("{name} = json_extract(enrichment_json, '{path}')"))
                .collect::<Vec<_>>()
                .join(", ");
            self.conn
                .execute(
                    &format!("UPDATE nodes SET {set_clause} WHERE enrichment_json IS NOT NULL"),
                    (),
                )
                .await?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn ensure_schema_is_idempotent() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("first ensure_schema");
        // Calling it again must not error (every statement is IF NOT EXISTS).
        storage.ensure_schema().await.expect("second ensure_schema");
    }

    #[tokio::test]
    async fn schema_creates_core_and_checkpoint_tables() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");

        for table in ["artifacts", "nodes", "edges", "ingest_checkpoints"] {
            let mut rows = storage
                .conn
                .query(
                    "SELECT name FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                )
                .await
                .expect("query sqlite_master");
            let row = rows
                .next()
                .await
                .expect("row fetch")
                .unwrap_or_else(|| panic!("table {table} was not created"));
            let name: String = row.get(0).expect("name column");
            assert_eq!(name, table);
        }
    }

    /// A database created before the checkpoint protocol gains the new table
    /// additively, and a second migration remains an idempotent no-op.
    #[tokio::test]
    async fn legacy_schema_upgrades_with_ingest_checkpoints_idempotently() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage
            .conn
            .execute_batch(
                "CREATE TABLE artifacts (
                    artifact_id TEXT NOT NULL,
                    branch TEXT NOT NULL,
                    display_name TEXT NOT NULL,
                    latest_version INTEGER NOT NULL,
                    PRIMARY KEY (artifact_id, branch)
                );",
            )
            .await
            .expect("legacy artifacts table");

        storage.ensure_schema().await.expect("upgrade schema");
        storage
            .ensure_schema()
            .await
            .expect("idempotent re-upgrade");

        let mut rows = storage
            .conn
            .query(
                "SELECT sql FROM sqlite_master
                 WHERE type = 'table' AND name = 'ingest_checkpoints'",
                (),
            )
            .await
            .expect("query sqlite_master");
        let row = rows
            .next()
            .await
            .expect("row fetch")
            .expect("checkpoint table");
        let sql: String = row.get(0).expect("table sql");
        assert!(sql.contains("PRIMARY KEY (artifact_id, branch)"));
        assert!(sql.contains("state IN ('applied', 'finalized')"));

        let mut columns = storage
            .conn
            .query(
                "SELECT name FROM pragma_table_info('ingest_checkpoints')",
                (),
            )
            .await
            .expect("checkpoint columns");
        let mut names = Vec::new();
        while let Some(row) = columns.next().await.expect("column row") {
            names.push(row.get::<String>(0).expect("column name"));
        }
        for (column, _) in INGEST_CHECKPOINT_PUBLICATION_COLUMNS {
            assert!(names.iter().any(|name| name == column), "missing {column}");
        }
    }

    #[tokio::test]
    async fn ingest_checkpoint_schema_rejects_invalid_digest_state_and_payload_cardinality() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");

        let invalid_rows = [
            // Non-canonical request digest.
            "INSERT INTO ingest_checkpoints VALUES (
                'a', 'main', 2000000, 1000000,
                0, NULL, NULL, NULL, NULL, NULL, 'ABC',
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'applied', 1, x'01', 0, 0, 0, 0, 0, 0, NULL
            )",
            // Unknown durable state.
            "INSERT INTO ingest_checkpoints VALUES (
                'b', 'main', 2000000, 1000000,
                0, NULL, NULL, NULL, NULL, NULL,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'reserved', 1, x'01', 0, 0, 0, 0, 0, 0, NULL
            )",
            // Applied rows cannot carry a final receipt.
            "INSERT INTO ingest_checkpoints VALUES (
                'c', 'main', 2000000, 1000000,
                0, NULL, NULL, NULL, NULL, NULL,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'applied', 1, x'01', 0, 0, 0, 0, 0, 0, x'02'
            )",
            // Finalized rows require a non-empty final receipt.
            "INSERT INTO ingest_checkpoints VALUES (
                'd', 'main', 2000000, 1000000,
                0, NULL, NULL, NULL, NULL, NULL,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'finalized', 1, x'01', 0, 0, 0, 0, 0, 0, x''
            )",
            // Explicit absence cannot carry mapping payload.
            "INSERT INTO ingest_checkpoints VALUES (
                'e', 'main', 2000000, 1000000,
                0, 2000000, NULL, NULL, NULL, NULL,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'applied', 1, x'01', 0, 0, 0, 0, 0, 0, NULL
            )",
            // Present mapping release value and scheme are inseparable.
            "INSERT INTO ingest_checkpoints VALUES (
                'f', 'main', 2000000, 1000000,
                1, 2000000, 42, NULL, NULL, NULL,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'applied', 1, x'01', 0, 0, 0, 0, 0, 0, NULL
            )",
            // Mapping snapshot must be the candidate being published.
            "INSERT INTO ingest_checkpoints VALUES (
                'g', 'main', 2000000, 1000000,
                1, 3000000, NULL, NULL, NULL, NULL,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'applied', 1, x'01', 0, 0, 0, 0, 0, 0, NULL
            )",
        ];

        for sql in invalid_rows {
            assert!(
                storage.conn.execute(sql, ()).await.is_err(),
                "constraint accepted invalid row: {sql}"
            );
        }
    }

    /// Three-valued-logic lock on the `publication_mapping_*` table CHECK.
    ///
    /// SQLite ACCEPTS a CHECK that evaluates to NULL — only an explicit FALSE
    /// rejects. Before the `IS NOT NULL` guards, arms such as
    /// `publication_mapping_scheme IN (...)` went NULL on a NULL scheme, so a
    /// half-populated mapping produced `FALSE OR NULL OR FALSE` = NULL and
    /// persisted silently. This probes BOTH directions on the SAME table: every
    /// three-valued hole must reject, and every legitimate mapping shape
    /// (absent, full release+scheme, release-less label/hash) must still insert
    /// — so a future "simplification" that drops a guard, or one that
    /// over-tightens into rejecting real writes, fails here.
    #[tokio::test]
    async fn ingest_checkpoint_publication_mapping_check_is_null_safe() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");

        // Only the six `publication_mapping_*` columns vary; everything else is
        // a valid `applied` checkpoint at candidate 2000000.
        let row = |id: &str, mapping: &str| {
            format!(
                "INSERT INTO ingest_checkpoints VALUES (
                    '{id}', 'main', 2000000, 1000000, {mapping},
                    'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                    'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                    'applied', 1, x'01', 0, 0, 0, 0, 0, 0, NULL
                )"
            )
        };

        // present, snapshot, version, scheme, label, git_hash
        let rejected = [
            // Release value without its scheme (the NULL-accepted hole).
            ("h1", "1, 2000000, 42, NULL, NULL, NULL"),
            // Scheme without its release value (mirror hole).
            ("h2", "1, 2000000, NULL, 'semver_bitpack', NULL, NULL"),
            // Present mapping carrying no snapshot at all.
            ("h3", "1, NULL, NULL, NULL, NULL, NULL"),
            ("h4", "1, NULL, 7, 'git_ordinal', NULL, NULL"),
            // Already-FALSE arms: negative release, unknown scheme.
            ("h5", "1, 2000000, -1, 'semver_bitpack', NULL, NULL"),
            ("h6", "1, 2000000, 42, 'bogus', NULL, NULL"),
        ];
        for (id, mapping) in rejected {
            let sql = row(id, mapping);
            assert!(
                storage.conn.execute(&sql, ()).await.is_err(),
                "constraint accepted invalid mapping row: {sql}"
            );
        }

        let accepted = [
            // Truthful absence.
            ("k1", "0, NULL, NULL, NULL, NULL, NULL"),
            // Full release identity, both schemes, zero is a valid release.
            ("k2", "1, 2000000, 0, 'semver_bitpack', NULL, NULL"),
            ("k3", "1, 2000000, 99, 'git_ordinal', 'v1.2.3', 'deadbeef'"),
            // Release-less publication intent: label/hash provenance only.
            ("k4", "1, 2000000, NULL, NULL, 'wip', 'cafebabe'"),
        ];
        for (id, mapping) in accepted {
            let sql = row(id, mapping);
            storage
                .conn
                .execute(&sql, ())
                .await
                .unwrap_or_else(|error| panic!("constraint rejected valid row {sql}: {error}"));
        }
    }

    /// The load-bearing regression proof for the inherent-vs-trait footgun
    /// this module's doc comment describes: calling the CONCRETE
    /// [`LibsqlStorage`]'s inherent `ensure_schema` via plain dot-syntax
    /// (`storage.ensure_schema()`, exactly how a call site with only
    /// `LibsqlStorage` — not `dyn Storage`/`impl Storage` — in scope resolves
    /// the call) must ALSO create `nodes_fts`. If a future change reverted
    /// this inherent method back to core-tables-only DDL (the historical bug
    /// this whole module exists to fix), this test — unlike a test that goes
    /// through `<LibsqlStorage as Storage>::ensure_schema`'s UFCS, which
    /// redundantly reruns the search/vector DDL regardless of what the
    /// inherent method does — would fail, because it exercises exactly the
    /// dot-syntax call path the bug lived in.
    #[tokio::test]
    async fn inherent_dot_syntax_ensure_schema_also_creates_the_fts_table() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        // Deliberately dot-syntax, not `Storage::ensure_schema(&storage)` —
        // this is the call shape the historical bug hid behind.
        storage.ensure_schema().await.expect("ensure_schema");

        let mut rows = storage
            .conn
            .query(
                "SELECT name FROM sqlite_master WHERE type='table' AND name='nodes_fts'",
                (),
            )
            .await
            .expect("query sqlite_master");
        let row = rows
            .next()
            .await
            .expect("row fetch")
            .expect("nodes_fts table was not created by the inherent ensure_schema");
        let name: String = row.get(0).expect("name column");
        assert_eq!(name, "nodes_fts");
    }

    /// U3 upgrade-path proof: a blob-enriched row written into a
    /// `nodes` table shaped BEFORE the promoted enrichment columns existed
    /// must become visible to `WHERE enrichment_status = ?` after
    /// [`LibsqlStorage::ensure_schema`] runs — i.e. `ensure_enrichment_columns`
    /// backfills the just-added columns from `enrichment_json`, not merely
    /// `ALTER`s them into existence NULL. Without the backfill this row stays
    /// permanently invisible to the promoted-column filter (it never
    /// re-upserts at the same `version_start`).
    #[tokio::test]
    async fn ensure_schema_backfills_promoted_columns_on_upgrade() {
        use hylla_model::{Enrichment, EnrichmentStatus};

        let storage = LibsqlStorage::open_in_memory().await.expect("open");

        // Pre-upgrade `nodes` shape: the base columns WITHOUT
        // enrichment_status/review_due/review_pass (exactly the DDL a database
        // created before those columns landed carries).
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
                "#,
            )
            .await
            .expect("seed pre-upgrade nodes table");

        // A blob-enriched row, serialized exactly as `apply` writes
        // `enrichment_json`, so the backfill's `json_extract` projection is
        // proven byte-compatible with the real write path.
        let enrichment = Enrichment {
            algo_provenance: "llm-summary@v1".into(),
            algo_version: "v1".into(),
            review_due: true,
            last_reviewed_at: None,
            review_pass: 7,
            status: EnrichmentStatus::Enriched,
            summary: "grounded".into(),
        };
        let blob = serde_json::to_string(&enrichment).expect("serialize enrichment");
        storage
            .conn
            .execute(
                "INSERT INTO nodes
                    (scope_kind, artifact_id, branch, node_id, kind, name,
                     version_start, enrichment_json)
                 VALUES ('CORPUS', 'a', 'main', 'n1', 'code.Function', 'f',
                     1, ?1)",
                [blob],
            )
            .await
            .expect("insert blob-enriched row");

        // The upgrade: adds the columns AND backfills them.
        storage
            .ensure_schema()
            .await
            .expect("ensure_schema upgrade");

        // The promoted-column filter now sees the row, with values matching
        // the blob (`enriched` / `review_due=1` / `review_pass=7`).
        let mut rows = storage
            .conn
            .query(
                "SELECT enrichment_status, review_due, review_pass FROM nodes
                 WHERE enrichment_status = 'enriched'",
                (),
            )
            .await
            .expect("filter query");
        let row = rows
            .next()
            .await
            .expect("row fetch")
            .expect("backfilled row must be visible to enrichment_status filter");
        assert_eq!(row.get::<String>(0).expect("status"), "enriched");
        assert_eq!(row.get::<i64>(1).expect("review_due"), 1);
        assert_eq!(row.get::<i64>(2).expect("review_pass"), 7);
    }

    /// Wt1 AC3 upgrade-path proof: a database whose `nodes`/`edges` tables were
    /// shaped BEFORE `veracity` existed must open fine after
    /// [`LibsqlStorage::ensure_schema`] adds the column additively, and its
    /// legacy rows must hydrate `veracity = None` THROUGH the real
    /// `row_to_node`/`row_to_edge` read path — NULL is the truthful legacy value
    /// (no external fact), never a fabricated backfill.
    ///
    /// The legacy fixture uses the EXACT tokens the adapter itself writes
    /// (`scope_columns`/apply): lowercase `scope_kind` (`artifact`/`corpus`),
    /// corpus rows carrying the EMPTY-string `artifact_id`/`branch` sentinel,
    /// and `artifact@branch/segment` node ids — so the rows survive
    /// `scope_from_columns`/`parse_node_id` hydration rather than only a raw
    /// `SELECT veracity` (which never exercised the reader). A corpus row is
    /// included to lock the empty-`artifact_id` hydration path too.
    #[tokio::test]
    async fn ensure_schema_adds_veracity_column_additively_and_legacy_rows_hydrate_none() {
        use std::num::NonZeroU32;

        use hylla_model::{ArtifactRef, EdgeQuery, NodeIdBuilder, NodeQuery, Scope};

        let storage = LibsqlStorage::open_in_memory().await.expect("open");

        // Real stored identity shapes: an artifact scope keyed by
        // (artifact_id, branch), plus a corpus row the adapter writes with the
        // empty-string artifact_id/branch sentinel.
        let artifact = ArtifactRef::new("github.com/me/foo", "main").expect("valid ref");
        let node_id = NodeIdBuilder::new(&artifact).segment("f").build();
        let from_id = NodeIdBuilder::new(&artifact).segment("n1").build();
        let to_id = NodeIdBuilder::new(&artifact).segment("n2").build();
        let corpus_id = NodeIdBuilder::new(&artifact).segment("concept").build();

        // Pre-veracity table shapes (no `veracity` column).
        storage
            .conn
            .execute_batch(
                r#"
                CREATE TABLE nodes (
                    scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                    node_id TEXT NOT NULL, kind TEXT NOT NULL, name TEXT NOT NULL,
                    file_path TEXT, locator_json TEXT,
                    version_start INTEGER NOT NULL, version_end INTEGER,
                    enrichment_json TEXT, content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
                );
                CREATE TABLE edges (
                    scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                    from_id TEXT NOT NULL, to_id TEXT NOT NULL, edge_family TEXT NOT NULL,
                    relation_kind TEXT NOT NULL DEFAULT '', algo_provenance TEXT NOT NULL,
                    confidence REAL NOT NULL, confidence_tier TEXT NOT NULL,
                    version_start INTEGER NOT NULL, version_end INTEGER,
                    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, version_start)
                );
                "#,
            )
            .await
            .expect("seed pre-veracity table shapes");

        // Bound-param inserts with the adapter's real tokens (lowercase
        // scope_kind; corpus row = empty artifact_id/branch).
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start)
                 VALUES ('artifact', ?1, 'main', ?2, 'code.Function', 'f', 1)",
                ("github.com/me/foo", node_id.as_str()),
            )
            .await
            .expect("seed legacy artifact node");
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start)
                 VALUES ('corpus', '', '', ?1, 'concept.Concept', 'c', 1)",
                [corpus_id.as_str()],
            )
            .await
            .expect("seed legacy corpus node");
        storage
            .conn
            .execute(
                "INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                    relation_kind, algo_provenance, confidence, confidence_tier, version_start)
                 VALUES ('artifact', ?1, 'main', ?2, ?3, 'depends_on', 'imports', 'ts@0.1.0', 0.9, 'EXTRACTED', 1)",
                ("github.com/me/foo", from_id.as_str(), to_id.as_str()),
            )
            .await
            .expect("seed legacy artifact edge");

        // The upgrade opens fine and adds the column additively.
        storage
            .ensure_schema()
            .await
            .expect("ensure_schema upgrade");

        let limit = NonZeroU32::new(16).expect("non-zero");

        // Artifact node hydrates through `row_to_node` with veracity None.
        let art_page = storage
            .nodes_page(
                NodeQuery {
                    scope: Some(Scope::Artifact(artifact.clone())),
                    ..Default::default()
                },
                limit,
                None,
            )
            .await
            .expect("read legacy artifact node");
        let art = art_page
            .items
            .iter()
            .find(|n| n.core.id == node_id)
            .expect("legacy artifact node hydrates");
        assert_eq!(
            art.core.veracity, None,
            "artifact node hydrates None veracity"
        );

        // Corpus node (empty artifact_id sentinel) hydrates through the same
        // reader with veracity None.
        let corpus_page = storage
            .nodes_page(
                NodeQuery {
                    scope: Some(Scope::Corpus),
                    ..Default::default()
                },
                limit,
                None,
            )
            .await
            .expect("read legacy corpus node");
        let corpus = corpus_page
            .items
            .iter()
            .find(|n| n.core.id == corpus_id)
            .expect("legacy corpus node hydrates");
        assert_eq!(
            corpus.core.veracity, None,
            "corpus node hydrates None veracity"
        );

        // Edge hydrates through `row_to_edge` with veracity None.
        let edge_page = storage
            .edges_page(
                EdgeQuery {
                    scope: Some(Scope::Artifact(artifact)),
                    ..Default::default()
                },
                limit,
                None,
            )
            .await
            .expect("read legacy edge");
        let edge = edge_page.items.first().expect("legacy edge hydrates");
        assert_eq!(edge.veracity, None, "edge hydrates None veracity");
        assert_eq!(edge.span, None, "pre-span edge hydrates no span");
    }

    /// E4C-0 AC(b) upgrade-path proof: a `nodes` table shaped BEFORE
    /// `embedding_rejected` existed must open fine after
    /// [`LibsqlStorage::ensure_schema`] runs [`ensure_embedding_rejected_column`]'s
    /// additive `ALTER TABLE ... ADD COLUMN` (present=false branch — the branch
    /// fresh dbs never take, since `CREATE TABLE nodes` already carries the
    /// column), and its legacy rows must hydrate `embedding_rejected = false`
    /// THROUGH the real `row_to_node` read path. `false` (=`0`) is the truthful
    /// legacy value (a pre-flag row was never over-cap embed-rejected), so the
    /// `NOT NULL DEFAULT 0` backfill touches zero rows — this locks that the
    /// migration neither errors on a legacy shape nor fabricates a `true`.
    ///
    /// Precedent-mirror of
    /// [`Self::ensure_schema_adds_veracity_column_additively_and_legacy_rows_hydrate_none`]
    /// (the veracity legacy test): the additive migration path had a dedicated
    /// legacy-shape test for `veracity` but not for `embedding_rejected` — the
    /// present=false ALTER branch otherwise executes in no test (fresh dbs make
    /// the presence-check always true), and `ensure_schema_is_idempotent` only
    /// hits the present=true no-op.
    #[tokio::test]
    async fn ensure_schema_adds_embedding_rejected_column_additively_and_legacy_rows_hydrate_false()
    {
        use std::num::NonZeroU32;

        use hylla_model::{ArtifactRef, NodeIdBuilder, NodeQuery, Scope};

        let storage = LibsqlStorage::open_in_memory().await.expect("open");

        let artifact = ArtifactRef::new("github.com/me/foo", "main").expect("valid ref");
        let node_id = NodeIdBuilder::new(&artifact).segment("f").build();

        // Pre-embedding_rejected `nodes` shape: the base columns WITHOUT
        // embedding_rejected (exactly the DDL a database created before that
        // column landed carries).
        storage
            .conn
            .execute_batch(
                r#"
                CREATE TABLE nodes (
                    scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                    node_id TEXT NOT NULL, kind TEXT NOT NULL, name TEXT NOT NULL,
                    file_path TEXT, locator_json TEXT,
                    version_start INTEGER NOT NULL, version_end INTEGER,
                    enrichment_json TEXT, content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
                );
                "#,
            )
            .await
            .expect("seed pre-embedding_rejected nodes table");

        // A legacy row with the adapter's real tokens (lowercase scope_kind).
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start)
                 VALUES ('artifact', ?1, 'main', ?2, 'code.Function', 'f', 1)",
                ("github.com/me/foo", node_id.as_str()),
            )
            .await
            .expect("seed legacy node");

        // The upgrade opens fine and takes the present=false ALTER branch.
        storage
            .ensure_schema()
            .await
            .expect("ensure_schema upgrade");

        // Column now genuinely exists (proves the ALTER, not a silent skip).
        let mut cols = storage
            .conn
            .query("SELECT name FROM pragma_table_info('nodes')", ())
            .await
            .expect("pragma_table_info");
        let mut has_col = false;
        while let Some(row) = cols.next().await.expect("col row") {
            if row.get::<String>(0).expect("col name") == "embedding_rejected" {
                has_col = true;
                break;
            }
        }
        assert!(
            has_col,
            "embedding_rejected column added additively by ensure_schema"
        );

        // Legacy row hydrates through `row_to_node` with embedding_rejected
        // false — the truthful legacy default, never a fabricated backfill.
        let limit = NonZeroU32::new(16).expect("non-zero");
        let page = storage
            .nodes_page(
                NodeQuery {
                    scope: Some(Scope::Artifact(artifact)),
                    ..Default::default()
                },
                limit,
                None,
            )
            .await
            .expect("read legacy node");
        let node = page
            .items
            .iter()
            .find(|n| n.core.id == node_id)
            .expect("legacy node hydrates");
        assert!(
            !node.core.embedding_rejected,
            "legacy node hydrates embedding_rejected false (never over-cap rejected)"
        );
        assert!(
            node.core.external_calls.is_empty(),
            "a legacy row recorded no external call"
        );
    }
}
