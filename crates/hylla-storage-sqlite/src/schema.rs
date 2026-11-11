//! Schema DDL for the embedded SQLite adapter.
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
//! ruling).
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
//! source of truth that `crate::reads::row_to_node` hydrates from; the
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

use rusqlite::{Connection, TransactionBehavior};

use crate::{SqliteError, SqliteStorage};

/// Column names of `table` in declaration order.
///
/// Read to the end and released before returning, so a caller may alter the
/// table next: SQLite refuses to change a table a statement is still reading.
fn table_columns(conn: &Connection, table: &str) -> Result<Vec<String>, SqliteError> {
    let mut stmt = conn.prepare(&format!("SELECT name FROM pragma_table_info('{table}')"))?;
    let mut rows = stmt.query(())?;
    let mut columns = Vec::new();
    while let Some(row) = rows.next()? {
        columns.push(row.get::<_, String>(0)?);
    }
    Ok(columns)
}

/// Whether `table` has a column named `column`.
fn has_column(conn: &Connection, table: &str, column: &str) -> Result<bool, SqliteError> {
    Ok(table_columns(conn, table)?
        .iter()
        .any(|name| name == column))
}

/// Reject ambiguous persisted axes before any schema repair can change the file.
pub(crate) fn require_temporal_shape(conn: &Connection) -> Result<(), SqliteError> {
    require_temporal_shape_for_classification(conn, false)
}

pub(crate) fn require_temporal_shape_for_classification(
    conn: &Connection,
    allow_missing_domain: bool,
) -> Result<(), SqliteError> {
    let checkpoint_columns = table_columns(conn, "ingest_checkpoints")?;
    if !checkpoint_columns.is_empty()
        && !checkpoint_columns
            .iter()
            .any(|column| column == "ingest_provenance")
    {
        return Err(SqliteError::IncompatibleTemporalSchema {
            table: "ingest_checkpoints".into(),
            detail: "exact candidate provenance is required; legacy clocks cannot be inferred"
                .into(),
        });
    }
    for table in ["nodes", "edges"] {
        let mut stmt = conn.prepare(&format!(
            "SELECT name, type, \"notnull\", pk FROM pragma_table_info('{table}')"
        ))?;
        let columns = stmt
            .query_map((), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, bool>(2)?,
                    row.get::<_, i64>(3)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if columns.is_empty() {
            continue;
        }
        let domain_absent = !columns.iter().any(|(name, ..)| name == "temporal_domain");
        if !(allow_missing_domain && domain_absent)
            && !columns.iter().any(|(name, kind, not_null, _)| {
                name == "temporal_domain" && kind.eq_ignore_ascii_case("TEXT") && *not_null
            })
        {
            return Err(SqliteError::IncompatibleTemporalSchema {
                table: table.into(),
                detail:
                    "temporal_domain must be TEXT NOT NULL; historical domains cannot be inferred"
                        .into(),
            });
        }
        for name in [
            "version_start",
            "version_end",
            "git_start",
            "git_end",
            "snapshot_start",
            "snapshot_end",
            "edit_start",
            "edit_end",
        ] {
            let nullable = name == "edit_end";
            if !columns.iter().any(|(column, kind, not_null, _)| {
                column == name && kind.eq_ignore_ascii_case("INTEGER") && (nullable || *not_null)
            }) {
                return Err(SqliteError::IncompatibleTemporalSchema {
                    table: table.into(),
                    detail: format!(
                        "{name} must be INTEGER{}",
                        if nullable { "" } else { " NOT NULL" }
                    ),
                });
            }
        }
        let key_clock = columns
            .iter()
            .filter(|(_, _, _, pk)| *pk > 0)
            .max_by_key(|(_, _, _, pk)| *pk);
        if !key_clock.is_some_and(|(name, _, _, _)| name == "edit_start") {
            return Err(SqliteError::IncompatibleTemporalSchema {
                table: table.into(),
                detail: "the row key must end in edit_start".into(),
            });
        }
    }
    Ok(())
}

/// One piece placement is all three span values or none.
macro_rules! edge_span_rule {
    () => {
        "(span_ordinal IS NULL) = (span_start IS NULL) AND (span_start IS NULL) = (span_end IS NULL)"
    };
}

/// The `edges` column list and constraints, shared by the fresh CREATE and the
/// legacy rebuild so the two can never describe different tables.
macro_rules! edges_columns {
    () => {
        concat!(
            r#"(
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
    version_start INTEGER NOT NULL CHECK (version_start >= 0 AND version_start < 9223372036854775807),
    version_end INTEGER NOT NULL DEFAULT 9223372036854775807,
    git_start INTEGER NOT NULL CHECK (git_start >= 0 AND git_start < 9223372036854775807),
    git_end INTEGER NOT NULL DEFAULT 9223372036854775807,
    snapshot_start INTEGER NOT NULL CHECK (snapshot_start >= 0 AND snapshot_start < 9223372036854775807),
    snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807
        CHECK (version_start <= version_end AND git_start <= git_end AND snapshot_start <= snapshot_end)
        CHECK (snapshot_end = 9223372036854775807 OR (version_end < 9223372036854775807 AND git_end < 9223372036854775807)),
    temporal_domain TEXT NOT NULL CHECK (temporal_domain IN ('corpus', 'work_edit')),
    edit_start INTEGER NOT NULL,
    edit_end INTEGER,
    span_ordinal INTEGER,
    span_start INTEGER,
    span_end INTEGER,
    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#",
    CHECK ("#,
            edge_span_rule!(),
            r#"),
    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, edit_start)
)"#
        )
    };
}

/// The `nodes` column list and key, shared by the fresh CREATE and the legacy
/// rebuild so the two can never describe different tables.
///
/// `uuid` names one version row (DL-217): a new window is a new row and so a
/// new uuid, while an in-place rewrite of the same window keeps its own.
macro_rules! nodes_columns {
    () => {
        concat!(
            r#"(
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    file_path TEXT,
    locator_json TEXT,
    version_start INTEGER NOT NULL CHECK (version_start >= 0 AND version_start < 9223372036854775807),
    version_end INTEGER NOT NULL DEFAULT 9223372036854775807,
    git_start INTEGER NOT NULL CHECK (git_start >= 0 AND git_start < 9223372036854775807),
    git_end INTEGER NOT NULL DEFAULT 9223372036854775807,
    snapshot_start INTEGER NOT NULL CHECK (snapshot_start >= 0 AND snapshot_start < 9223372036854775807),
    snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807
        CHECK (version_start <= version_end AND git_start <= git_end AND snapshot_start <= snapshot_end)
        CHECK (snapshot_end = 9223372036854775807 OR (version_end < 9223372036854775807 AND git_end < 9223372036854775807)),
    temporal_domain TEXT NOT NULL CHECK (temporal_domain IN ('corpus', 'work_edit')),
    edit_start INTEGER NOT NULL,
    edit_end INTEGER,
    enrichment_json TEXT,
    enrichment_status TEXT,
    review_due INTEGER,
    review_pass INTEGER,
    content TEXT,
    veracity REAL,
    embedding_rejected INTEGER NOT NULL DEFAULT 0,
    external_calls_json TEXT,
    split_label_json TEXT,
    structural_only INTEGER NOT NULL DEFAULT 0 CHECK (structural_only IN (0, 1)),
    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#",
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, edit_start)
)"#
        )
    };
}

/// The `external_facts` column list, shared by the fresh CREATE and the
/// rebuild that moved `retrieved_at` from epoch millis to the stored time form.
macro_rules! external_facts_columns {
    () => {
        concat!(
            r#"(
    rowid INTEGER PRIMARY KEY,
    doi TEXT NOT NULL,
    fact_kind TEXT NOT NULL,
    source TEXT NOT NULL,
    payload_json TEXT NOT NULL,
    retrieved_at TEXT NOT NULL CHECK (length(retrieved_at) = 24),
    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#"
)"#
        )
    };
}

/// The `artifacts` column list and key, shared by the fresh CREATE and the
/// uuid rebuild. So are the five macros after it, each for its own table.
macro_rules! artifacts_columns {
    () => {
        concat!(
            r#"(
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    display_name TEXT NOT NULL,
    latest_version INTEGER NOT NULL,
    split_label_json TEXT,
    structural_only INTEGER NOT NULL DEFAULT 0 CHECK (structural_only IN (0, 1)),
    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#",
    PRIMARY KEY (artifact_id, branch)
)"#
        )
    };
}

macro_rules! artifact_mutation_epochs_columns {
    () => {
        concat!(
            r#"(
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    epoch INTEGER NOT NULL CHECK (epoch >= 0),
    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#",
    PRIMARY KEY (artifact_id, branch)
)"#
        )
    };
}

macro_rules! snapshot_versions_columns {
    () => {
        concat!(
            r#"(
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    snapshot INTEGER NOT NULL,
    version INTEGER,
    scheme TEXT,
    label TEXT,
    git_hash TEXT,
    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#",
    PRIMARY KEY (artifact_id, branch, snapshot)
)"#
        )
    };
}

macro_rules! doi_nodes_columns {
    () => {
        concat!(
            r#"(
    doi TEXT NOT NULL,
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#",
    PRIMARY KEY (doi, scope_kind, artifact_id, branch, node_id)
)"#
        )
    };
}

macro_rules! activation_columns {
    () => {
        concat!(
            r#"(
    node_id TEXT PRIMARY KEY,
    usage_count INTEGER NOT NULL,
    last_used_snapshot INTEGER NOT NULL,
    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#"
)"#
        )
    };
}

macro_rules! ingest_checkpoints_columns {
    () => {
        concat!(
            r#"(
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
    ingest_provenance TEXT NOT NULL,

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

    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#",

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
)"#
        )
    };
}

/// The schema version this build writes into `PRAGMA user_version`.
///
/// 1: every node and edge version row carries a uuid, every snapshot a
/// creation time, and every stored time the one form in [`hylla_sqlite::utc`].
/// 2: every row of every other table carries a uuid too (DL-321); the
/// keyword index, an index over `nodes` rather than rows of its own, is the
/// one table without. A file stamped higher was written by a newer build and
/// is refused at open, because this build would read it through column
/// assumptions it predates.
pub const CORPUS_SCHEMA_VERSION: i64 = 2;

/// The tables version 2 gives a uuid per row, each with its rebuild scratch
/// name and full shape.
const UUID_TABLES: [(&str, &str, &str); 6] = [
    ("artifacts", "artifacts_uuid_rebuild", artifacts_columns!()),
    (
        "artifact_mutation_epochs",
        "artifact_mutation_epochs_uuid_rebuild",
        artifact_mutation_epochs_columns!(),
    ),
    (
        "snapshot_versions",
        "snapshot_versions_uuid_rebuild",
        snapshot_versions_columns!(),
    ),
    ("doi_nodes", "doi_nodes_uuid_rebuild", doi_nodes_columns!()),
    (
        "activation",
        "activation_uuid_rebuild",
        activation_columns!(),
    ),
    (
        "ingest_checkpoints",
        "ingest_checkpoints_uuid_rebuild",
        ingest_checkpoints_columns!(),
    ),
];

/// The rebuild scratch name for `nodes`.
const NODE_REBUILD_TABLE: &str = "nodes_uuid_rebuild";

/// The rebuild scratch name for `external_facts`.
const EXTERNAL_FACTS_REBUILD_TABLE: &str = "external_facts_time_rebuild";

/// The tables whose rows hold a snapshot window, and so date themselves
/// through the `snapshots` row of each end.
const WINDOWED_TABLES: [&str; 3] = ["nodes", "edges", "node_embeddings"];

/// The two triggers that give every snapshot a window of `table` names its
/// `snapshots` row, the first time any row names it.
///
/// The `WHEN` gate is what keeps this cheap: nearly every row names a
/// snapshot already dated, and the gate's index probe is all such a row
/// costs. On a 160 000-row apply in a release build, an ungated body (whose
/// `INSERT` opens its write cursors for every row) measured about +45% over
/// no dating, and the gate about +20%
/// (`measure_the_cost_of_dating_snapshots_on_apply`).
///
/// `WHERE NOT EXISTS` rather than `INSERT OR IGNORE`: a trigger statement's
/// conflict policy is overridden by the outer statement's, so an outer
/// `INSERT OR REPLACE` would turn an ignore into a replace and re-date the
/// snapshot. The probe has no conflict to resolve.
pub(crate) fn snapshot_trigger_sql(table: &str) -> String {
    date_trigger_sql(table, "snapshots", "snapshot", "snapshot", false)
}

fn ingest_date_trigger_sql(table: &str) -> String {
    date_trigger_sql(table, "ingest_dates", "ingest_count", "ingest_date", true)
}

fn date_trigger_sql(table: &str, dates: &str, key: &str, trigger: &str, ingest: bool) -> String {
    let undated = |end: &str| {
        format!(
            "(NEW.{end} IS NOT NULL AND NEW.{end} < 9223372036854775807 AND NOT EXISTS (
                 SELECT 1 FROM {dates}
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND {key} = NEW.{end}))"
        )
    };
    let record = |end: &str| {
        format!(
            "INSERT INTO {dates} (scope_kind, artifact_id, branch, {key}, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.{end}, {now}
                 WHERE {undated};",
            now = hylla_sqlite::utc::SQL_NOW,
            undated = undated(end),
        )
    };
    let (start, end) = if ingest {
        ("snapshot_start", "snapshot_end")
    } else if matches!(table, "nodes" | "edges") {
        ("edit_start", "edit_end")
    } else {
        ("version_start", "version_end")
    };
    let when = format!("{} OR {}", undated(start), undated(end));
    let body = format!("{}\n{}", record(start), record(end));
    format!(
        "SAVEPOINT replace_{table}_{trigger};
DROP TRIGGER IF EXISTS {table}_{trigger}_ai;
DROP TRIGGER IF EXISTS {table}_{trigger}_au;
CREATE TRIGGER {table}_{trigger}_ai AFTER INSERT ON {table}
    WHEN {when} BEGIN
{body}
END;
CREATE TRIGGER {table}_{trigger}_au
    AFTER UPDATE OF {start}, {end} ON {table}
    WHEN {when} BEGIN
{body}
END;
RELEASE replace_{table}_{trigger};"
    )
}

/// Untagged dates written by ingest-clock triggers cannot be assigned to the
/// edit clock. Refuse before DDL rather than guess from equal integer keys.
fn require_unambiguous_snapshot_dates(conn: &Connection) -> Result<(), SqliteError> {
    let mixed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='trigger'
         AND name IN ('nodes_snapshot_ai','nodes_snapshot_au','edges_snapshot_ai','edges_snapshot_au')
         AND (instr(sql, 'NEW.snapshot_start') > 0 OR instr(sql, 'NEW.snapshot_end') > 0))",
        (),
        |row| row.get(0),
    )?;
    if mixed && !table_columns(conn, "snapshots")?.is_empty() {
        let populated: bool =
            conn.query_row("SELECT EXISTS(SELECT 1 FROM snapshots)", (), |row| {
                row.get(0)
            })?;
        if populated {
            return Err(SqliteError::IncompatibleTemporalSchema {
                table: "snapshots".into(),
                detail: "untagged dates were written by mixed ingest/edit triggers; exact date provenance is required before repair".into(),
            });
        }
    }
    Ok(())
}

/// The span clause as stored in `sqlite_master`; its absence marks an `edges`
/// table created before the rule existed.
const EDGE_SPAN_CHECK_SQL: &str = concat!("CHECK (", edge_span_rule!(), ")");

/// Scratch name for the checked `edges` table while it is filled.
const EDGE_REBUILD_TABLE: &str = "edges_span_rebuild";

/// The full schema DDL, run as one `execute_batch` call inside the one
/// operation that owns the store's connection, so no reader of this store sees
/// it half created.
const SCHEMA_SQL: &str = concat!(
    r#"
CREATE TABLE IF NOT EXISTS artifacts "#,
    artifacts_columns!(),
    r#";

-- Monotonic durable ABA token for every artifact-scoped mutation. Absence is
-- epoch zero; rows are created only by the first successful mutation.
CREATE TABLE IF NOT EXISTS artifact_mutation_epochs "#,
    artifact_mutation_epochs_columns!(),
    r#";

CREATE TABLE IF NOT EXISTS nodes "#,
    nodes_columns!(),
    r#";

-- Identity lookups ride the primary key's own index, whose leading columns
-- are the identity. A second index over those columns alone answered nothing
-- the key's index cannot, and every write paid for it, so a database that
-- still holds one sheds it here.
DROP INDEX IF EXISTS idx_nodes_identity;

CREATE INDEX IF NOT EXISTS idx_nodes_open_by_file
    ON nodes (scope_kind, artifact_id, branch, file_path)
    WHERE snapshot_end = 9223372036854775807 AND edit_end IS NULL;

CREATE TABLE IF NOT EXISTS edges "#,
    edges_columns!(),
    r#";

-- As for nodes: the primary key's index leads with the edge identity.
DROP INDEX IF EXISTS idx_edges_identity;

-- Open-edge lookup by `to_id` (F-D1 MIN-2): eviction's incident-edge close
-- (crate::apply::close_incident_edges) probes per retired node on BOTH endpoints.
-- The `from_id` side rides the primary key's leading columns; the `to_id` side
-- had no index, forcing a full-scope open-edge scan under the write lock. This
-- partial index (open rows only) serves the indexed per-node `to_id` lookup.
CREATE INDEX IF NOT EXISTS idx_edges_open_by_to
    ON edges (scope_kind, artifact_id, branch, to_id)
    WHERE snapshot_end = 9223372036854775807 AND edit_end IS NULL;

CREATE TABLE IF NOT EXISTS snapshot_versions "#,
    snapshot_versions_columns!(),
    r#";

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

-- One row per snapshot any window names: when it was made, in the one stored
-- time form. Node, edge and embedding rows carry no time of their own; each
-- dates itself through the snapshot at either end of its window (DL-595 item
-- 1). `backfilled` marks a snapshot older than this table, whose time is only
-- when it was first seen here, an upper bound on when it was made.
CREATE TABLE IF NOT EXISTS snapshots (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    snapshot INTEGER NOT NULL,
    created_at TEXT NOT NULL CHECK (length(created_at) = 24),
    backfilled INTEGER NOT NULL DEFAULT 0 CHECK (backfilled IN (0, 1)),
    uuid TEXT NOT NULL UNIQUE "#,
    hylla_sqlite::uuid_v4_default!(),
    r#",
    PRIMARY KEY (scope_kind, artifact_id, branch, snapshot)
);

CREATE TABLE IF NOT EXISTS ingest_dates (
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    ingest_count INTEGER NOT NULL CHECK (ingest_count >= 0 AND ingest_count < 9223372036854775807),
    created_at TEXT NOT NULL CHECK (length(created_at) = 24),
    backfilled INTEGER NOT NULL DEFAULT 0 CHECK (backfilled IN (0, 1)),
    uuid TEXT NOT NULL UNIQUE "#,
    hylla_sqlite::uuid_v4_default!(),
    r#",
    PRIMARY KEY (scope_kind, artifact_id, branch, ingest_count)
);

CREATE TABLE IF NOT EXISTS external_facts "#,
    external_facts_columns!(),
    r#";

CREATE INDEX IF NOT EXISTS idx_external_facts_doi
    ON external_facts (doi, retrieved_at, rowid);

CREATE TABLE IF NOT EXISTS doi_nodes "#,
    doi_nodes_columns!(),
    r#";

CREATE INDEX IF NOT EXISTS idx_doi_nodes_doi ON doi_nodes (doi);

CREATE TABLE IF NOT EXISTS activation "#,
    activation_columns!(),
    r#";

-- One retained durable ingest checkpoint per artifact/branch. Absence is the
-- implicit pre-apply state: candidate structure, embeddings, reports, and the
-- `applied` row commit in one transaction; head + final receipt commit in the
-- second. There is deliberately no durable reservation/lease state.
CREATE TABLE IF NOT EXISTS ingest_checkpoints "#,
    ingest_checkpoints_columns!(),
    r#";

CREATE TABLE IF NOT EXISTS ingest_producer_state (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    release_scheme TEXT NOT NULL CHECK(release_scheme IN ('semver_bitpack','release_draft')),
    last_actual_release INTEGER,
    release_position INTEGER NOT NULL CHECK(release_position >= 0 AND release_position < 9223372036854775807),
    release_draft INTEGER NOT NULL CHECK(release_draft IN (0,1)),
    ingest_count INTEGER NOT NULL CHECK(ingest_count >= 1 AND ingest_count < 9223372036854775807),
    git_hash TEXT,
    git_ordinal INTEGER,
    provenance TEXT NOT NULL,
    uuid TEXT NOT NULL UNIQUE "#,
    hylla_sqlite::uuid_v4_default!(),
    r#",
    CHECK ((git_hash IS NULL AND git_ordinal IS NULL) OR (git_hash IS NOT NULL AND length(git_hash)>0 AND git_ordinal IS NOT NULL AND git_ordinal>=0 AND git_ordinal<9223372036854775807)),
    PRIMARY KEY (artifact_id, branch)
);

-- Publication evidence only: existing heads are never backfilled.
CREATE TABLE IF NOT EXISTS committed_head_positions (
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    head INTEGER NOT NULL CHECK(head >= 0 AND (head < 1000000 OR head % 1000000 = 0)),
    position TEXT NOT NULL,
    uuid TEXT NOT NULL UNIQUE "#,
    hylla_sqlite::uuid_v4_default!(),
    r#",
    PRIMARY KEY (artifact_id, branch, head)
);

CREATE TABLE IF NOT EXISTS summary_replacements_due (
    scope_kind TEXT NOT NULL CHECK (scope_kind = 'artifact'),
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    version_start INTEGER NOT NULL,
    generation_uuid TEXT NOT NULL,
    invalidated_at INTEGER NOT NULL CHECK (invalidated_at > version_start),
    uuid TEXT NOT NULL UNIQUE "#,
    hylla_sqlite::uuid_v4_default!(),
    r#",
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start, invalidated_at)
);
"#
);

/// The three promoted enrichment columns, `(name, sql_type, json_path)`,
/// added additively to a pre-existing `nodes` table by
/// [`ensure_enrichment_columns`]. Kept in sync with the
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
/// columns. Run AFTER [`ensure_enrichment_columns`] — a database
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

/// The expression matches the high-water aggregates so retained history needs
/// one endpoint seek per table, not a scan of every window in the scope.
const HIGH_WATER_INDEX_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_nodes_high_water
    ON nodes (scope_kind, artifact_id, branch, COALESCE(edit_end, edit_start));
CREATE INDEX IF NOT EXISTS idx_edges_high_water
    ON edges (scope_kind, artifact_id, branch, COALESCE(edit_end, edit_start));
CREATE INDEX IF NOT EXISTS idx_nodes_opened
    ON nodes (scope_kind, artifact_id, branch, edit_start);
CREATE INDEX IF NOT EXISTS idx_edges_opened
    ON edges (scope_kind, artifact_id, branch, edit_start);
"#;

const SUPERSEDED_EDIT_INDEX_DROP_SQL: &str = r#"
DROP INDEX IF EXISTS idx_edges_into;
DROP INDEX IF EXISTS idx_nodes_closed;
DROP INDEX IF EXISTS idx_edges_closed;
DROP INDEX IF EXISTS idx_nodes_closed_edit_v2;
DROP INDEX IF EXISTS idx_edges_closed_edit_v2;
"#;

const EDIT_READ_INDEX_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_edges_into_edit_v2
    ON edges (scope_kind, artifact_id, branch, to_id, from_id, edge_family, relation_kind, edit_start);
CREATE INDEX IF NOT EXISTS idx_nodes_closed_edit_v3
    ON nodes (scope_kind, artifact_id, branch, edit_end, node_id, edit_start) WHERE edit_end IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_edges_closed_edit_v3
    ON edges (scope_kind, artifact_id, branch, edit_end, from_id, to_id, edge_family, relation_kind, edit_start) WHERE edit_end IS NOT NULL;
"#;

/// One entry per open node window, so a read of an identity's open row seeks
/// that row alone. The primary key's index holds every version of the
/// identity and not `version_end`, so the same read through it walks the whole
/// history; a board column that has taken thousands of cards holds thousands.
/// A read is allowed this index only when its own WHERE holds the term
/// `version_end IS NULL` as written here.
const OPEN_NODE_INDEX_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_nodes_open
    ON nodes (scope_kind, artifact_id, branch, node_id) WHERE snapshot_end = 9223372036854775807 AND edit_end IS NULL;
"#;

impl SqliteStorage {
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
    /// `<SqliteStorage as Storage>::ensure_schema`, which additionally ran
    /// [`SqliteStorage::ensure_search_schema`]/[`SqliteStorage::ensure_vector_schema`]).
    /// Because Rust resolves `some_sqlite_storage.ensure_schema()` to this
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
    /// Returns [`SqliteError::IncompatibleTemporalSchema`] before DDL if existing
    /// graph tables cannot represent the independent temporal axes.
    /// Returns [`SqliteError::Backend`] if a schema statement fails.
    pub async fn ensure_schema(&self) -> Result<(), SqliteError> {
        self.ensure_schema_inner(
            #[cfg(test)]
            false,
        )
        .await
    }

    async fn ensure_schema_inner(
        &self,
        #[cfg(test)] fail_after_index_drops: bool,
    ) -> Result<(), SqliteError> {
        let this = self.clone();
        self.conn
            .with_conn(move |conn| {
                // Before any DDL: a newer build's file is refused untouched.
                read_schema_version(conn)?;
                crate::role::validate_stamp(conn, this.role)?;
                require_temporal_shape(conn)?;
                require_unambiguous_snapshot_dates(conn)?;
                conn.execute_batch(SCHEMA_SQL)?;
                ensure_enrichment_columns(conn)?;
                ensure_snapshot_version_scheme_column(conn)?;
                ensure_ingest_checkpoint_publication_columns(conn)?;
                ensure_veracity_columns(conn)?;
                ensure_edge_span_columns(conn)?;
                ensure_embedding_rejected_column(conn)?;
                ensure_external_calls_column(conn)?;
                ensure_split_label_columns(conn)?;
                ensure_structural_only_columns(conn)?;
                // The rebuilds run after every additive column, so a legacy
                // table already carries each column the full shape declares.
                ensure_nodes_uuid(conn)?;
                ensure_edge_span_check(conn)?;
                ensure_external_facts_time(conn)?;
                // A refused rebuild must retain the indexes it can retry with.
                // Replace owned indexes atomically only after every rebuild commits.
                let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                crate::role::install_graph_guards(&tx, this.role)?;
                crate::temporal::ensure_indexes(&tx)?;
                tx.execute_batch(HIGH_WATER_INDEX_SQL)?;
                tx.execute_batch(SUPERSEDED_EDIT_INDEX_DROP_SQL)?;
                #[cfg(test)]
                if fail_after_index_drops {
                    // Invocation-local failure keeps parallel migrations independent.
                    tx.execute_batch("SELECT hylla_test_index_replacement_fault();")?;
                }
                tx.execute_batch(EDIT_READ_INDEX_SQL)?;
                tx.execute_batch(OPEN_NODE_INDEX_SQL)?;
                tx.execute_batch(ENRICHMENT_INDEX_SQL)?;
                tx.commit()?;
                Self::ensure_search_schema_ungated(conn)?;
                this.ensure_vector_schema_ungated(conn)?;
                let dates_tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
                for table in ["nodes", "edges"] {
                    dates_tx.execute_batch(&snapshot_trigger_sql(table))?;
                    dates_tx.execute_batch(&ingest_date_trigger_sql(table))?;
                }
                let dates_ready: bool = dates_tx.query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='date_clock_namespaces_ready')",
                    (), |row| row.get(0),
                )?;
                if !dates_ready {
                    backfill_snapshot_times(&dates_tx, &hylla_sqlite::utc::now()?)?;
                    backfill_ingest_dates(&dates_tx)?;
                    // A durable completion marker prevents a whole-graph scan on
                    // every open. It commits with both namespaces' coverage.
                    dates_tx.execute_batch(concat!(
                        "CREATE TABLE date_clock_namespaces_ready (version INTEGER PRIMARY KEY CHECK(version=1), uuid TEXT NOT NULL UNIQUE ",
                        hylla_sqlite::uuid_v4_default!(),
                        "); INSERT INTO date_clock_namespaces_ready(version) VALUES(1)",
                    ))?;
                }
                dates_tx.commit()?;
                stamp_schema_version(conn)?;
                // A write sweeps only what it closed, so an orphan an older
                // build left is retired here, once per open. After the stamp,
                // so its closes never take an upgrade's backfill time. A row it
                // cannot repair, or any error that stops it, does not stop the
                // open; it is held as a warning.
                this.record_embedding_sweep_warning(crate::vector::embedding_sweep_at_open(conn)?);
                Ok(())
            })
            .await
    }

    /// The schema version stamped on this file: 0 before this build first
    /// opened it, [`CORPUS_SCHEMA_VERSION`] after.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooNew`] for a file a newer build wrote;
    /// [`SqliteError::Backend`] on a driver failure.
    pub async fn schema_version(&self) -> Result<i64, SqliteError> {
        self.conn.with_read(|conn| read_schema_version(conn)).await
    }
}

impl SqliteStorage {
    pub async fn ensure_work_receipt_schema(&self) -> Result<(), SqliteError> {
        if self.role != hylla_model::GraphRole::Work {
            return Err(hylla_model::GraphRoleError::Mismatch {
                declared: hylla_model::GraphRole::Work,
                stored: self.role,
            }
            .into());
        }
        self.conn
            .with_conn(|conn| {
                ensure_work_receipt_projection(conn)?;
                crate::work_embedding_jobs::ensure_schema(conn)
            })
            .await?;
        self.work_projection_schema
            .store(true, std::sync::atomic::Ordering::Release);
        Ok(())
    }
}

/// The column a stored card row holds a place in: its own, or for a run's card the one
/// its body holds. An archived card holds none, so a column's read never walks them,
/// and a key of NULL keeps the row in the index for the read of every card. A partial
/// index cannot say archived: that read needs those rows too. A board read compares
/// this with a column name, so it must repeat the index's expression exactly. The guard
/// keeps a row of bad JSON writable and out of every column.
pub(crate) const WORK_CARD_PLACE: &str = "(CASE WHEN json_valid(content) THEN CASE WHEN json_type(content, '$.archived') IS 'true' THEN NULL ELSE COALESCE(json_extract(content, '$.column'), json_extract(content, '$.body')) END END)";

/// The end of a row's window as a pin sees it, so a read seeks past the versions closed
/// before its pin. A working close counts as no end, because a committed pin still sees
/// that row. `edit_end IS NULL` as a partial index would lose a card moved after the
/// reader took its pin. The scale must be a literal: an index holds no bound value. A
/// test holds it to `Snapshot::SCALE`.
pub(crate) const WORK_LIVE_END: &str = "(CASE WHEN edit_end IS NULL OR edit_end % 1000000 <> 0 THEN 9223372036854775807 ELSE edit_end END)";

/// What makes a question a settings request. A row of bad JSON counts, so it reaches
/// the reader instead of disappearing as an ordinary question. A read must repeat this
/// text exactly to be allowed the partial index that holds it.
pub(crate) const WORK_QUESTION_IS_REQUEST: &str = "CASE WHEN json_valid(content) THEN json_extract(content, '$.settings_approval.state') = 'request' ELSE 1 END";

/// Finds a column's open cards, a card's open windows, a card's thread, a question's
/// answers and the settings requests with no read of any other card, closed version,
/// receipt or ordinary question. SQLite maintains these in the same write as the row, so
/// they have no ready state that could go stale. The edge indexes stay out of the corpus
/// schema: `idx_edges_into_edit_v2` is shared with every corpus edge write, and only the work
/// graph asks these.
fn ensure_work_board_read_indexes(conn: &Connection) -> Result<(), SqliteError> {
    conn.execute_batch(&format!(
        "DROP INDEX IF EXISTS idx_work_card_place;
         CREATE INDEX IF NOT EXISTS idx_work_card_open_place ON nodes
         (scope_kind, artifact_id, branch, {WORK_CARD_PLACE}, {WORK_LIVE_END}, node_id, edit_start, edit_end)
         WHERE kind='work.card';
         CREATE INDEX IF NOT EXISTS idx_work_card_live ON nodes
         (scope_kind, artifact_id, branch, node_id, {WORK_LIVE_END}, edit_start, edit_end)
         WHERE kind='work.card';
         CREATE INDEX IF NOT EXISTS idx_work_on_into ON edges
         (scope_kind, artifact_id, branch, to_id, {WORK_LIVE_END}, from_id, edit_start, edit_end)
         WHERE relation_kind = 'on';
         CREATE INDEX IF NOT EXISTS idx_work_answers_into ON edges
         (scope_kind, artifact_id, branch, to_id, {WORK_LIVE_END}, from_id, edit_start, edit_end)
         WHERE relation_kind = 'answers';
         CREATE INDEX IF NOT EXISTS idx_work_requests ON nodes
         (scope_kind, artifact_id, branch, node_id, edit_start, edit_end)
         WHERE kind='work.question' AND {WORK_QUESTION_IS_REQUEST};"
    ))?;
    Ok(())
}

// Projection `version_start` keys the source row's edit clock, not its release axis.
fn ensure_work_receipt_projection(conn: &mut Connection) -> Result<(), SqliteError> {
    // Apart from the check below: a file that lacks only these indexes keeps its
    // projections valid. The dropped name is a shape nothing reads, which every card
    // write would otherwise go on paying for.
    ensure_work_board_read_indexes(conn)?;
    let initialized: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_work_receipt_recipient') AND EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_work_addressed_recipient') AND (SELECT count(*) FROM sqlite_master WHERE type='trigger' AND name IN ('work_addressed_nodes_INSERT','work_addressed_nodes_UPDATE','work_addressed_nodes_DELETE')) = 3 AND (SELECT count(*) FROM sqlite_master WHERE type='trigger' AND name IN ('work_receipt_nodes_INSERT','work_receipt_nodes_UPDATE','work_receipt_nodes_DELETE','work_receipt_edges_INSERT','work_receipt_edges_UPDATE','work_receipt_edges_DELETE')) = 6",
        [], |row| row.get(0),
    )?;
    if initialized {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS work_receipt_projection_state (
            uuid TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
            scope_kind TEXT NOT NULL,
            artifact_id TEXT NOT NULL,
            branch TEXT NOT NULL,
            generation INTEGER NOT NULL DEFAULT 0,
            validated_generation INTEGER,
            PRIMARY KEY (scope_kind, artifact_id, branch)
        );
        CREATE TABLE IF NOT EXISTS work_receipt_routes (
            uuid TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
            scope_kind TEXT NOT NULL,
            artifact_id TEXT NOT NULL,
            branch TEXT NOT NULL,
            node_id TEXT NOT NULL,
            version_start INTEGER NOT NULL,
            recipient TEXT NOT NULL,
            PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
        );
        CREATE INDEX IF NOT EXISTS idx_work_receipt_recipient
            ON work_receipt_routes (scope_kind, artifact_id, branch, recipient, node_id, version_start);",
    )?;
    tx.execute("UPDATE work_receipt_projection_state SET generation=generation+1, validated_generation=NULL", [])?;
    tx.execute_batch(
        "CREATE TABLE IF NOT EXISTS work_addressed_projection_state (
            uuid TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
            scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
            generation INTEGER NOT NULL DEFAULT 0, validated_generation INTEGER,
            PRIMARY KEY(scope_kind,artifact_id,branch)
        );
        CREATE TABLE IF NOT EXISTS work_addressed_versions (
            uuid TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
            scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
            node_id TEXT NOT NULL, version_start INTEGER NOT NULL, validation_content TEXT NOT NULL,
            PRIMARY KEY(scope_kind,artifact_id,branch,node_id,version_start)
        );
        CREATE TABLE IF NOT EXISTS work_addressed_routes (
            uuid TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
            scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
            node_id TEXT NOT NULL, version_start INTEGER NOT NULL, recipient TEXT NOT NULL,
            PRIMARY KEY(scope_kind,artifact_id,branch,node_id,version_start,recipient)
        );
        CREATE INDEX IF NOT EXISTS idx_work_addressed_recipient ON work_addressed_routes
            (scope_kind,artifact_id,branch,recipient,node_id,version_start);
        UPDATE work_addressed_projection_state SET generation=generation+1,validated_generation=NULL;"
    )?;
    let relevant = |reference: &str| {
        format!("{reference}.kind IN ('work.card','work.comment','work.question','work.answer')")
    };
    for (action, reference) in [("INSERT", "NEW"), ("DELETE", "OLD")] {
        tx.execute_batch(&format!(
            "DROP TRIGGER IF EXISTS work_addressed_nodes_{action};
             CREATE TRIGGER work_addressed_nodes_{action} AFTER {action} ON nodes WHEN {} BEGIN
             INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation)
             VALUES({reference}.scope_kind,{reference}.artifact_id,{reference}.branch,1)
             ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET generation=generation+1,validated_generation=NULL;
             END;", relevant(reference)
        ))?;
    }
    tx.execute_batch(&format!(
        "DROP TRIGGER IF EXISTS work_addressed_nodes_UPDATE;
         CREATE TRIGGER work_addressed_nodes_UPDATE AFTER UPDATE ON nodes WHEN ({}) OR ({}) BEGIN
         INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation)
         VALUES(OLD.scope_kind,OLD.artifact_id,OLD.branch,1)
         ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET generation=generation+1,validated_generation=NULL;
         INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation)
         SELECT NEW.scope_kind,NEW.artifact_id,NEW.branch,1
         WHERE OLD.scope_kind!=NEW.scope_kind OR OLD.artifact_id!=NEW.artifact_id OR OLD.branch!=NEW.branch
         ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET generation=generation+1,validated_generation=NULL;
         END;", relevant("OLD"), relevant("NEW")
    ))?;
    // Source references also cover receipts whose stored kind has become corrupt.
    for table in ["nodes", "edges"] {
        let relevant = |reference: &str| {
            if table == "nodes" {
                format!(
                    "({reference}.kind = 'work.receipt' OR EXISTS (SELECT 1 FROM edges WHERE scope_kind={reference}.scope_kind AND artifact_id={reference}.artifact_id AND branch={reference}.branch AND from_id={reference}.node_id AND relation_kind='receipt_of'))"
                )
            } else {
                format!("{reference}.relation_kind = 'receipt_of'")
            }
        };
        for (action, reference) in [("INSERT", "NEW"), ("DELETE", "OLD")] {
            let predicate = relevant(reference);
            tx.execute_batch(&format!(
                "DROP TRIGGER IF EXISTS work_receipt_{table}_{action};
                 CREATE TRIGGER work_receipt_{table}_{action}
                 AFTER {action} ON {table} WHEN {predicate} BEGIN
                 INSERT INTO work_receipt_projection_state (scope_kind,artifact_id,branch,generation)
                 VALUES ({reference}.scope_kind,{reference}.artifact_id,{reference}.branch,1)
                 ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE
                 SET generation=generation+1, validated_generation=NULL;
                 END;"
            ))?;
        }
        let predicate = format!("({}) OR ({})", relevant("OLD"), relevant("NEW"));
        tx.execute_batch(&format!(
            "DROP TRIGGER IF EXISTS work_receipt_{table}_UPDATE;
             CREATE TRIGGER work_receipt_{table}_UPDATE
             AFTER UPDATE ON {table} WHEN {predicate} BEGIN
             INSERT INTO work_receipt_projection_state (scope_kind,artifact_id,branch,generation)
             VALUES (OLD.scope_kind,OLD.artifact_id,OLD.branch,1)
             ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE
             SET generation=generation+1, validated_generation=NULL;
             INSERT INTO work_receipt_projection_state (scope_kind,artifact_id,branch,generation)
             SELECT NEW.scope_kind,NEW.artifact_id,NEW.branch,1
             WHERE OLD.scope_kind != NEW.scope_kind OR OLD.artifact_id != NEW.artifact_id OR OLD.branch != NEW.branch
             ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE
             SET generation=generation+1, validated_generation=NULL;
             END;"
        ))?;
    }
    tx.commit()?;
    Ok(())
}

/// Reads `PRAGMA user_version`, refusing a file stamped by a newer build.
pub(crate) fn read_schema_version(conn: &Connection) -> Result<i64, SqliteError> {
    let found: i64 = conn.query_row("PRAGMA user_version", (), |row| row.get(0))?;
    if found > CORPUS_SCHEMA_VERSION {
        return Err(SqliteError::SchemaTooNew {
            found,
            supported: CORPUS_SCHEMA_VERSION,
        });
    }
    Ok(found)
}

/// Runs the one-time steps a file below [`CORPUS_SCHEMA_VERSION`] still owes
/// and stamps it, all in one transaction, so a crash before the commit leaves
/// the file unstamped and the next open repeats the whole step.
///
/// The steps, each run only by a file below its version:
/// 1. every snapshot a window already names gets its `snapshots` row, marked
///    `backfilled` because when it was made was never recorded;
/// 2. every table in [`UUID_TABLES`] still without a `uuid` column is rebuilt
///    to its full shape, minting one per existing row and keeping each rowid.
///
/// The version read happens under the write lock, so two handles opening one
/// legacy file cannot both run them.
fn stamp_schema_version(conn: &mut Connection) -> Result<(), SqliteError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found = read_schema_version(&tx)?;
    if found == CORPUS_SCHEMA_VERSION {
        return Ok(tx.commit()?);
    }
    if found < 1 {
        backfill_snapshot_times(&tx, &hylla_sqlite::utc::now()?)?;
    }
    if found < 2 {
        for (table, scratch, columns_ddl) in UUID_TABLES {
            if !has_column(&tx, table, "uuid")? {
                rebuild_table(&tx, table, scratch, columns_ddl, &[])?;
            }
        }
    }
    // `PRAGMA user_version` takes no bound parameter; the value is this
    // crate's own constant.
    tx.execute_batch(&format!("PRAGMA user_version = {CORPUS_SCHEMA_VERSION}"))?;
    Ok(tx.commit()?)
}

/// Only graph rows carry ingest windows. Older ingest dates are first-seen
/// bounds, never copied from the untagged edit-date namespace.
fn backfill_ingest_dates(tx: &Connection) -> Result<(), SqliteError> {
    let seen = hylla_sqlite::utc::now()?;
    for table in ["nodes", "edges"] {
        tx.execute(
            &format!(
                "INSERT INTO ingest_dates
                 (scope_kind, artifact_id, branch, ingest_count, created_at, backfilled)
                 SELECT scope_kind, artifact_id, branch, ingest_count, ?1, 1 FROM (
                   SELECT scope_kind, artifact_id, branch, snapshot_start AS ingest_count FROM {table}
                   UNION SELECT scope_kind, artifact_id, branch, snapshot_end FROM {table}
                   WHERE snapshot_end < 9223372036854775807
                 ) AS named WHERE NOT EXISTS (
                   SELECT 1 FROM ingest_dates d WHERE d.scope_kind=named.scope_kind
                   AND d.artifact_id=named.artifact_id AND d.branch=named.branch
                   AND d.ingest_count=named.ingest_count)"
            ),
            [seen.as_str()],
        )?;
    }
    Ok(())
}

/// Dates every snapshot a window already names, as `backfilled`, at
/// [`backfilled_time`] of the upgrade running at `upgraded_at`.
fn backfill_snapshot_times(tx: &Connection, upgraded_at: &str) -> Result<(), SqliteError> {
    let seen = backfilled_time(upgraded_at)?;
    for table in WINDOWED_TABLES {
        let present: bool = tx.query_row(
            "SELECT EXISTS (SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?1)",
            [table],
            |row| row.get(0),
        )?;
        if !present {
            continue;
        }
        let (start, end) = if matches!(table, "nodes" | "edges") {
            ("edit_start", "edit_end")
        } else {
            ("version_start", "version_end")
        };
        tx.execute(
            &format!(
                "INSERT INTO snapshots
                     (scope_kind, artifact_id, branch, snapshot, created_at, backfilled)
                 SELECT scope_kind, artifact_id, branch, snapshot, ?1, 1 FROM (
                     SELECT scope_kind, artifact_id, branch, {start} AS snapshot
                         FROM {table}
                     UNION
                     SELECT scope_kind, artifact_id, branch, {end}
                         FROM {table} WHERE {end} IS NOT NULL AND {end} < 9223372036854775807
                 ) AS named
                 WHERE NOT EXISTS (
                     SELECT 1 FROM snapshots AS s
                     WHERE s.scope_kind = named.scope_kind AND s.artifact_id = named.artifact_id
                       AND s.branch = named.branch AND s.snapshot = named.snapshot)"
            ),
            [seen.as_str()],
        )?;
    }
    Ok(())
}

/// The time given a snapshot made before times were recorded: one second
/// before the upgrade that found it (DL-601 item 2), so it sorts before every
/// snapshot the upgraded file goes on to make, never level with one.
///
/// # Errors
/// [`SqliteError::Time`] when `upgraded_at` is not the stored form, or lies
/// within a second of the earliest storable instant.
fn backfilled_time(upgraded_at: &str) -> Result<String, SqliteError> {
    let upgraded_ms = hylla_sqlite::utc::parse_ms(upgraded_at)?;
    Ok(hylla_sqlite::utc::format_ms(upgraded_ms - 1_000)?)
}

/// Rebuilds a `nodes` table that predates its `uuid` column, so every
/// existing version row gets one exactly once.
///
/// Rowids are carried over: `nodes_fts` is an external-content index keyed
/// by them, so a rebuild that renumbered rows would point every keyword hit
/// at the wrong node.
///
/// # Errors
/// As [`rebuild_table`]; the table is left unchanged on any failure.
fn ensure_nodes_uuid(conn: &mut Connection) -> Result<(), SqliteError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !has_column(&tx, "nodes", "uuid")? {
        rebuild_table(&tx, "nodes", NODE_REBUILD_TABLE, nodes_columns!(), &[])?;
    }
    Ok(tx.commit()?)
}

/// Rebuilds an `external_facts` table whose `retrieved_at` still holds epoch
/// millis, converting each to the one stored time form and giving each row a
/// uuid. A value no four-digit year can hold has no stored form, and SQLite
/// would render some of those in 24 characters anyway, so the range is
/// checked first and such a row refuses the whole step.
///
/// # Errors
/// [`SqliteError::CorruptRow`] naming the first unstorable value, with the
/// table unchanged; otherwise as [`rebuild_table`].
fn ensure_external_facts_time(conn: &mut Connection) -> Result<(), SqliteError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if !has_column(&tx, "external_facts", "uuid")? {
        let unstorable: Option<(i64, String)> = {
            let mut stmt = tx.prepare(&format!(
                "SELECT rowid, CAST(retrieved_at AS TEXT) FROM external_facts
                 WHERE typeof(retrieved_at) <> 'integer'
                    OR retrieved_at < {min} OR retrieved_at > {max} LIMIT 1",
                min = hylla_sqlite::utc::MIN_MS,
                max = hylla_sqlite::utc::MAX_MS,
            ))?;
            let mut rows = stmt.query(())?;
            match rows.next()? {
                Some(row) => Some((row.get(0)?, row.get(1)?)),
                None => None,
            }
        };
        if let Some((rowid, value)) = unstorable {
            return Err(SqliteError::CorruptRow(format!(
                "external_facts row {rowid} has retrieved_at {value}, which is not epoch \
                 millis from the year 0000 to 9999; nothing was converted"
            )));
        }
        rebuild_table(
            &tx,
            "external_facts",
            EXTERNAL_FACTS_REBUILD_TABLE,
            external_facts_columns!(),
            &[(
                "retrieved_at",
                hylla_sqlite::utc_from_ms_sql!("retrieved_at"),
            )],
        )?;
    }
    Ok(tx.commit()?)
}

/// Rebuilds `table` to `columns_ddl` inside the caller's transaction: create
/// the scratch table, copy every row with its rowid (each column through its
/// entry in `convert` when it has one), drop, rename, and replay the old
/// table's own indexes and triggers.
///
/// # Errors
/// [`SqliteError::CorruptRow`] naming a column the new shape has no place
/// for, before anything is copied. [`SqliteError::Backend`] on any SQL
/// failure, including a row the new shape's constraints refuse.
pub(crate) fn rebuild_table(
    tx: &Connection,
    table: &str,
    scratch: &str,
    columns_ddl: &str,
    convert: &[(&str, &str)],
) -> Result<(), SqliteError> {
    let mut dependents = Vec::new();
    {
        let mut stmt = tx.prepare(
            "SELECT sql FROM sqlite_master
                     WHERE tbl_name = ?1 AND type IN ('index', 'trigger') AND sql IS NOT NULL",
        )?;
        let mut rows = stmt.query([table])?;
        while let Some(row) = rows.next()? {
            dependents.push(row.get::<_, String>(0)?);
        }
    }

    tx.execute(&format!("CREATE TABLE {scratch} {columns_ddl}"), ())?;
    let rebuilt = table_columns(tx, scratch)?;
    let legacy = table_columns(tx, table)?;
    if let Some(stray) = legacy.iter().find(|column| !rebuilt.contains(*column)) {
        return Err(SqliteError::CorruptRow(format!(
            "{table} column {stray} has no place in the rebuilt table; nothing was copied"
        )));
    }
    let values = legacy
        .iter()
        .map(|column| {
            convert
                .iter()
                .find(|(name, _)| name == column)
                .map_or_else(|| column.clone(), |(_, expr)| (*expr).to_owned())
        })
        .collect::<Vec<_>>()
        .join(", ");
    let columns = legacy.join(", ");
    // A table that names its rowid already copies it as a column.
    let (rowid_column, rowid_value) = if legacy.iter().any(|column| column == "rowid") {
        ("", "")
    } else {
        ("rowid, ", "rowid, ")
    };
    tx.execute(
        &format!(
            "INSERT INTO {scratch} ({rowid_column}{columns}) \
             SELECT {rowid_value}{values} FROM {table}"
        ),
        (),
    )?;
    tx.execute(&format!("DROP TABLE {table}"), ())?;
    tx.execute(&format!("ALTER TABLE {scratch} RENAME TO {table}"), ())?;
    for sql in dependents {
        tx.execute_batch(&sql)?;
    }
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
/// [`SqliteError::Backend`] if the `pragma_table_info` query or the
/// `ALTER TABLE` fails.
fn ensure_snapshot_version_scheme_column(conn: &Connection) -> Result<(), SqliteError> {
    if !has_column(conn, "snapshot_versions", "scheme")? {
        conn.execute("ALTER TABLE snapshot_versions ADD COLUMN scheme TEXT", ())?;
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
/// [`SqliteError::Backend`] if schema inspection or an additive column
/// migration fails.
fn ensure_ingest_checkpoint_publication_columns(conn: &Connection) -> Result<(), SqliteError> {
    for (column, definition) in INGEST_CHECKPOINT_PUBLICATION_COLUMNS {
        if !has_column(conn, "ingest_checkpoints", column)? {
            conn.execute(
                &format!("ALTER TABLE ingest_checkpoints ADD COLUMN {column} {definition}"),
                (),
            )?;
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
/// [`ensure_snapshot_version_scheme_column`].
///
/// # Errors
/// [`SqliteError::Backend`] if a `pragma_table_info` query or an
/// `ALTER TABLE` fails.
fn ensure_veracity_columns(conn: &Connection) -> Result<(), SqliteError> {
    for table in ["nodes", "edges"] {
        if !has_column(conn, table, "veracity")? {
            conn.execute(&format!("ALTER TABLE {table} ADD COLUMN veracity REAL"), ())?;
        }
    }
    Ok(())
}

/// Additively grows a pre-existing `edges` table with the nullable
/// `span_ordinal` / `span_start` / `span_end` columns. Touches zero rows:
/// a legacy edge placed no piece, and NULL is exactly that. `ALTER TABLE`
/// cannot add the all-or-none CHECK; [`ensure_edge_span_check`]
/// rebuilds the table to carry it.
///
/// # Errors
/// [`SqliteError::Backend`] if a `pragma_table_info` query or an
/// `ALTER TABLE` fails.
fn ensure_edge_span_columns(conn: &Connection) -> Result<(), SqliteError> {
    let present: BTreeSet<String> = table_columns(conn, "edges")?.into_iter().collect();
    for column in EDGE_SPAN_COLUMNS {
        if !present.contains(*column) {
            conn.execute(
                &format!("ALTER TABLE edges ADD COLUMN {column} INTEGER"),
                (),
            )?;
        }
    }
    Ok(())
}

/// Rebuilds an `edges` table that lacks the span all-or-none CHECK or the
/// per-version-row `uuid`, so a database created before either enforces it on
/// write like a fresh one, and every existing edge row gets a uuid once.
///
/// One immediate transaction: scan, create, copy, drop, rename, and replay
/// of the old table's own indexes and triggers. Any failure rolls back to
/// the untouched legacy table, and the next open retries from scratch.
/// Nothing else depends on `edges`: no foreign key, view, FTS or vector
/// index names it.
///
/// # Errors
/// [`SqliteError::CorruptRow`] naming the first row that breaks the rule,
/// or a column the checked table has no place for — the table is left
/// unchanged, never copied lossily. [`SqliteError::Backend`] on any SQL
/// failure.
fn ensure_edge_span_check(conn: &mut Connection) -> Result<(), SqliteError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let table_sql: String = {
        let mut stmt =
            tx.prepare("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'edges'")?;
        let mut rows = stmt.query(())?;
        match rows.next()? {
            Some(row) => row.get(0)?,
            None => return Err(SqliteError::CorruptRow("edges table is missing".into())),
        }
    };
    if table_sql.contains(EDGE_SPAN_CHECK_SQL) && has_column(&tx, "edges", "uuid")? {
        return Ok(());
    }

    {
        let mut stmt = tx.prepare(concat!(
            "SELECT scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                            relation_kind, version_start, span_ordinal, span_start, span_end
                         FROM edges WHERE NOT (",
            edge_span_rule!(),
            ") LIMIT 1"
        ))?;
        let mut rows = stmt.query(())?;
        if let Some(row) = rows.next()? {
            return Err(SqliteError::CorruptRow(format!(
                "edges row has a partial span, so the span CHECK cannot be added: \
                     scope_kind={} artifact_id={} branch={} from_id={} to_id={} \
                     edge_family={} relation_kind={} version_start={} \
                     ordinal={:?} start={:?} end={:?}",
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, String>(3)?,
                row.get::<_, String>(4)?,
                row.get::<_, String>(5)?,
                row.get::<_, String>(6)?,
                row.get::<_, i64>(7)?,
                row.get::<_, Option<i64>>(8)?,
                row.get::<_, Option<i64>>(9)?,
                row.get::<_, Option<i64>>(10)?,
            )));
        }
    }

    rebuild_table(&tx, "edges", EDGE_REBUILD_TABLE, edges_columns!(), &[])?;
    tx.commit()?;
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
/// [`ensure_veracity_columns`].
///
/// # Errors
/// [`SqliteError::Backend`] if the `pragma_table_info` query or the
/// `ALTER TABLE` fails.
fn ensure_embedding_rejected_column(conn: &Connection) -> Result<(), SqliteError> {
    if !has_column(conn, "nodes", "embedding_rejected")? {
        conn.execute(
            "ALTER TABLE nodes ADD COLUMN embedding_rejected INTEGER NOT NULL DEFAULT 0",
            (),
        )?;
    }
    Ok(())
}

/// Additively grows a pre-existing `nodes` table with the nullable
/// `external_calls_json` column. Touches no row: NULL reads back as no
/// external call, which is what every row written before the column
/// recorded.
///
/// # Errors
/// [`SqliteError::Backend`] if the `pragma_table_info` query or the
/// `ALTER TABLE` fails.
fn ensure_external_calls_column(conn: &Connection) -> Result<(), SqliteError> {
    if !has_column(conn, "nodes", "external_calls_json")? {
        conn.execute("ALTER TABLE nodes ADD COLUMN external_calls_json TEXT", ())?;
    }
    Ok(())
}

/// Additively grows pre-existing `nodes` and `artifacts` tables with the
/// nullable `split_label_json` column (DL-386 item 2). Touches no row:
/// NULL reads back as no label, which is what every row written before
/// the column recorded, since no route cut by size before it existed.
///
/// # Errors
/// [`SqliteError::Backend`] if a `pragma_table_info` query or an
/// `ALTER TABLE` fails.
fn ensure_split_label_columns(conn: &Connection) -> Result<(), SqliteError> {
    for table in ["nodes", "artifacts"] {
        if !has_column(conn, table, "split_label_json")? {
            conn.execute(
                &format!("ALTER TABLE {table} ADD COLUMN split_label_json TEXT"),
                (),
            )?;
        }
    }
    Ok(())
}

/// Additively grows pre-existing `nodes` and `artifacts` tables with the
/// `structural_only` flag (DL-320 item 4). Every row written before the
/// column came from an ingest that embedded eligible content or refused, so
/// `0` is the truth for all of them.
///
/// # Errors
/// [`SqliteError::Backend`] if a `pragma_table_info` query or an
/// `ALTER TABLE` fails.
fn ensure_structural_only_columns(conn: &Connection) -> Result<(), SqliteError> {
    for table in ["nodes", "artifacts"] {
        if !has_column(conn, table, "structural_only")? {
            conn.execute(
                &format!(
                    "ALTER TABLE {table} ADD COLUMN structural_only INTEGER NOT NULL \
                             DEFAULT 0 CHECK (structural_only IN (0, 1))"
                ),
                (),
            )?;
        }
    }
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
/// Returns [`SqliteError::Backend`] if the `pragma_table_info` query, any
/// `ALTER TABLE`, or the backfill `UPDATE` fails.
fn ensure_enrichment_columns(conn: &Connection) -> Result<(), SqliteError> {
    let existing: std::collections::HashSet<String> =
        table_columns(conn, "nodes")?.into_iter().collect();
    let mut added: Vec<(&str, &str)> = Vec::new();
    for (name, sql_type, json_path) in ENRICHMENT_COLUMNS {
        if !existing.contains(*name) {
            conn.execute(
                &format!("ALTER TABLE nodes ADD COLUMN {name} {sql_type}"),
                (),
            )?;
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
        conn.execute(
            &format!("UPDATE nodes SET {set_clause} WHERE enrichment_json IS NOT NULL"),
            (),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Index keys in order. Axis probes also admit indexes whose only predicate
    /// is the declared corpus domain; other partial predicates are not coverage.
    /// Unnamed expression keys stay `None` for conservative prefix checks.
    async fn index_keys(
        storage: &SqliteStorage,
        table: &str,
        include_corpus_domain: bool,
    ) -> Vec<(String, Vec<Option<String>>)> {
        let mut names = storage
            .conn
            .query(
                "SELECT i.name FROM pragma_index_list(?1) i
                 LEFT JOIN sqlite_master m ON m.type = 'index' AND m.name = i.name
                 WHERE i.partial = 0 OR (?2 AND substr(m.sql, instr(m.sql, ' WHERE ')) = ' WHERE temporal_domain=''corpus''')
                 ORDER BY i.name",
                (table, include_corpus_domain),
            )
            .await
            .expect("index list");
        let mut indexes = Vec::new();
        while let Some(row) = names.next().await.expect("index row") {
            let name: String = row.get(0).expect("name");
            let mut columns = storage
                .conn
                .query(
                    "SELECT name FROM pragma_index_info(?1) ORDER BY seqno",
                    [name.as_str()],
                )
                .await
                .expect("index info");
            let mut cols = Vec::new();
            while let Some(col) = columns.next().await.expect("column row") {
                cols.push(col.get::<Option<String>>(0).expect("column"));
            }
            indexes.push((name, cols));
        }
        indexes
    }

    /// Every write pays for every index, so no full index on the graph tables
    /// may answer only what another already answers: none leads with exactly
    /// the columns of another. A database still holding the identity indexes
    /// that duplicated the primary keys' leading columns sheds them on open.
    #[tokio::test]
    async fn no_graph_index_repeats_the_leading_columns_of_another() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        storage
            .conn
            .execute_batch(
                "CREATE INDEX idx_nodes_identity
                     ON nodes (scope_kind, artifact_id, branch, node_id);
                 CREATE INDEX idx_edges_identity
                     ON edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                               relation_kind);",
            )
            .await
            .expect("an older database's identity indexes");
        storage.ensure_schema().await.expect("reopen");

        for table in ["nodes", "edges"] {
            let indexes = index_keys(&storage, table, false).await;
            assert!(
                indexes
                    .iter()
                    .any(|(name, _)| name.starts_with("sqlite_autoindex")),
                "{table}: the primary key's index is listed: {indexes:?}"
            );
            for (name, cols) in &indexes {
                for (other, other_cols) in &indexes {
                    assert!(
                        name == other || !other_cols.starts_with(cols),
                        "{table}: {name} {cols:?} only repeats the lead of {other} {other_cols:?}"
                    );
                }
            }
        }
    }

    #[tokio::test]
    async fn three_axes_have_integer_endpoints_open_sentinels_and_independent_indexes() {
        use hylla_model::{ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Scope, Snapshot};
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open real SQLite");
        storage.ensure_schema().await.expect("fresh schema");
        let artifact = ArtifactRef::new("github.com/fixture/three-axes", "main").expect("artifact");
        let snapshot = Snapshot::committed(1).expect("committed snapshot").value();
        let from = make_node(&artifact, "from", snapshot);
        let to = make_node(&artifact, "to", snapshot);
        let edge = Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "fixture".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: from.version,
            axes: from.axes,
            span: None,
        };
        let mut changes = make_changeset(Scope::Artifact(artifact), vec![from, to]);
        changes.edges.push(edge);
        storage
            .apply(changes)
            .await
            .expect("current public apply API");

        let mut defects = Vec::new();
        let schema_version = storage.schema_version().await.expect("schema version");
        if schema_version != 2 {
            defects.push(format!("schema version is {schema_version}, expected 2"));
        }
        for (table, expected_rows) in [("nodes", 2_i64), ("edges", 1_i64)] {
            let indexes = index_keys(&storage, table, true).await;
            let table_defects = storage.conn.with_read(move |conn| {
                let mut defects = Vec::new();
                let columns: Vec<(String, String, bool)> = conn
                    .prepare("SELECT name, type, \"notnull\" FROM pragma_table_info(?1)")?
                    .query_map([table], |row| {
                        Ok((row.get(0)?, row.get(1)?, row.get(2)?))
                    })?
                    .collect::<Result<_, _>>()?;
                let rows: i64 = conn.query_row(
                    &format!("SELECT count(*) FROM {table}"), (), |row| row.get(0),
                )?;
                assert_eq!(rows, expected_rows, "{table}: non-vacuous public write control");
                for axis in ["version", "git", "snapshot"] {
                    for bound in ["start", "end"] {
                        let endpoint = format!("{axis}_{bound}");
                        if let Some((_, ty, not_null)) = columns.iter()
                            .find(|(name, ..)| name == &endpoint)
                        {
                            if !ty.eq_ignore_ascii_case("INTEGER") || !not_null {
                                defects.push(format!("{table}.{endpoint}: expected INTEGER NOT NULL, found {ty} notnull={not_null}"));
                            }
                            if bound == "end" {
                                let open: i64 = conn.query_row(
                                    &format!("SELECT count(*) FROM {table} WHERE {endpoint} = ?1 AND typeof({endpoint}) = 'integer'"),
                                    [i64::MAX], |row| row.get(0),
                                )?;
                                if open != rows {
                                    defects.push(format!("{table}.{endpoint}: {open}/{rows} public-API rows have integer open end {}", i64::MAX));
                                }
                            }
                        } else {
                            defects.push(format!("{table}.{endpoint}: missing top-level column"));
                        }
                        // A range on another endpoint cannot serve an independent comparison.
                        let indexed = indexes.iter().any(|(_, keys)| {
                            keys.iter().position(|key| key.as_deref() == Some(endpoint.as_str()))
                                .is_some_and(|position| keys[..position].iter().all(|key| {
                                    matches!(key.as_deref(), Some("scope_kind" | "artifact_id" | "branch"))
                                }))
                        });
                        if !indexed {
                            defects.push(format!("{table}.{endpoint}: no independent range index (optionally scope-prefixed)"));
                        }
                    }
                    let start = format!("{axis}_start");
                    let end = format!("{axis}_end");
                    if [start.as_str(), end.as_str()].iter().all(|endpoint| {
                        columns.iter().any(|(name, ..)| name == endpoint)
                    }) {
                        conn.execute_batch("SAVEPOINT axis_constraint_probe")?;
                        // A closed snapshot axis is a retirement, which also ends the
                        // other two; that rule is not what this probe tests.
                        let retire = if axis == "snapshot" {
                            ", version_end = version_start, git_end = git_start"
                        } else {
                            ""
                        };
                        conn.execute(
                            &format!("UPDATE {table} SET {start} = 0, {end} = 0{retire}"), (),
                        )?;
                        let reversed = conn.execute(
                            &format!("UPDATE {table} SET {start} = 1, {end} = 0"), (),
                        );
                        conn.execute_batch("ROLLBACK TO axis_constraint_probe; RELEASE axis_constraint_probe")?;
                        match reversed {
                            Err(rusqlite::Error::SqliteFailure(error, _))
                                if error.extended_code == rusqlite::ffi::SQLITE_CONSTRAINT_CHECK => {}
                            outcome => defects.push(format!("{table}.{axis}: expected CHECK rejection of start > end, found {outcome:?}")),
                        }
                    }
                }
                Ok(defects)
            }).await.expect("inspect real table columns, stored rows and range constraints");
            defects.extend(table_defects);
        }
        assert!(
            defects.is_empty(),
            "three-axis schema defects:\n{}",
            defects.join("\n")
        );
    }

    #[tokio::test]
    async fn ensure_schema_is_idempotent() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("first ensure_schema");
        // Calling it again must not error (every statement is IF NOT EXISTS).
        storage.ensure_schema().await.expect("second ensure_schema");
    }

    async fn assert_high_water_indexes(storage: &SqliteStorage) {
        storage
            .conn
            .with_read(|conn| {
                for (table, index) in [
                    ("nodes", "idx_nodes_high_water"),
                    ("edges", "idx_edges_high_water"),
                ] {
                    let ddl: String = conn.query_row(
                        "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1 AND tbl_name = ?2",
                        (index, table),
                        |row| row.get(0),
                    )?;
                    assert_eq!(
                        ddl,
                        format!("CREATE INDEX {index}\n    ON {table} (scope_kind, artifact_id, branch, COALESCE(edit_end, edit_start))")
                    );
                }
                Ok(())
            })
            .await
            .expect("high-water expression indexes");
    }

    #[tokio::test]
    async fn edit_read_indexes_match_their_seek_and_order_columns() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        assert_edit_read_indexes(&storage).await;
    }

    async fn assert_edit_read_indexes(storage: &SqliteStorage) {
        storage
            .conn
            .with_read(|conn| {
                for (index, expected) in [
                    (
                        "idx_edges_into_edit_v2",
                        "CREATE INDEX idx_edges_into_edit_v2\n    ON edges (scope_kind, artifact_id, branch, to_id, from_id, edge_family, relation_kind, edit_start)",
                    ),
                    (
                        "idx_nodes_closed_edit_v3",
                        "CREATE INDEX idx_nodes_closed_edit_v3\n    ON nodes (scope_kind, artifact_id, branch, edit_end, node_id, edit_start) WHERE edit_end IS NOT NULL",
                    ),
                    (
                        "idx_edges_closed_edit_v3",
                        "CREATE INDEX idx_edges_closed_edit_v3\n    ON edges (scope_kind, artifact_id, branch, edit_end, from_id, to_id, edge_family, relation_kind, edit_start) WHERE edit_end IS NOT NULL",
                    ),
                ] {
                    let ddl: String = conn.query_row(
                        "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
                        [index],
                        |row| row.get(0),
                    )?;
                    assert_eq!(ddl, expected, "{index}");
                }
                Ok(())
            })
            .await
            .expect("edit read indexes");
    }

    const SUPERSEDED_EDIT_INDEX_SQL: &str = r#"
        DROP INDEX IF EXISTS idx_edges_into_edit_v2;
        DROP INDEX IF EXISTS idx_nodes_closed_edit_v3;
        DROP INDEX IF EXISTS idx_edges_closed_edit_v3;
        CREATE INDEX idx_edges_into
            ON edges (scope_kind, artifact_id, branch, to_id, version_start);
        CREATE INDEX idx_nodes_closed
            ON nodes (scope_kind, artifact_id, branch, version_end) WHERE version_end IS NOT NULL;
        CREATE INDEX idx_edges_closed
            ON edges (scope_kind, artifact_id, branch, version_end) WHERE version_end IS NOT NULL;
    "#;

    async fn edit_index_schema(storage: &SqliteStorage) -> Vec<(String, String)> {
        storage
            .conn
            .with_read(|conn| {
                let mut stmt = conn.prepare(
                    "SELECT name, sql FROM sqlite_master WHERE type = 'index'
                     AND name IN ('idx_edges_into', 'idx_nodes_closed', 'idx_edges_closed',
                         'idx_nodes_closed_edit_v2', 'idx_edges_closed_edit_v2',
                         'idx_edges_into_edit_v2', 'idx_nodes_closed_edit_v3', 'idx_edges_closed_edit_v3')
                     ORDER BY name",
                )?;
                let rows = stmt.query_map((), |row| Ok((row.get(0)?, row.get(1)?)))?;
                Ok(rows.collect::<Result<Vec<_>, _>>()?)
            })
            .await
            .expect("edit index schema")
    }

    #[tokio::test]
    async fn ensure_schema_replaces_superseded_edit_indexes_on_existing_database() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch(SUPERSEDED_EDIT_INDEX_SQL)
            .await
            .expect("old indexes");
        let old = edit_index_schema(&storage).await;
        assert_eq!(old.len(), 3);
        drop(storage);

        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        storage.ensure_schema().await.expect("repair indexes");
        assert_edit_read_indexes(&storage).await;
        let repaired = edit_index_schema(&storage).await;
        assert_eq!(
            repaired
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            [
                "idx_edges_closed_edit_v3",
                "idx_edges_into_edit_v2",
                "idx_nodes_closed_edit_v3"
            ],
            "only repaired physical definitions remain",
        );
        storage.ensure_schema().await.expect("idempotent repair");
        assert_eq!(edit_index_schema(&storage).await, repaired);
    }

    async fn assert_populated_old_edit_indexes(storage: &SqliteStorage) {
        storage.conn.with_read(|conn| {
            // A finite-end comparison remains a predicate even on NOT NULL axes.
            for sql in [
                "SELECT COUNT(*) FROM nodes INDEXED BY idx_nodes_closed WHERE scope_kind='artifact' AND artifact_id='rollback' AND branch='main' AND version_end < 9223372036854775807",
                "SELECT COUNT(*) FROM edges INDEXED BY idx_edges_closed WHERE scope_kind='artifact' AND artifact_id='rollback' AND branch='main' AND version_end < 9223372036854775807",
                "SELECT COUNT(*) FROM edges INDEXED BY idx_edges_into WHERE scope_kind='artifact' AND artifact_id='rollback' AND branch='main' AND to_id='b'",
            ] {
                assert_eq!(conn.query_row(sql, (), |row| row.get::<_, i64>(0))?, 1);
            }
            Ok(())
        }).await.expect("old indexes serve populated queries");
    }

    #[tokio::test]
    async fn corpus_endpoint_indexes_replace_atomically_and_preserve_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("partial-axes.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        storage.conn.with_conn(|conn| {
            for table in ["nodes", "edges"] {
                for axis in ["version", "git", "snapshot"] {
                    for endpoint in ["start", "end"] {
                        let name = format!("idx_{table}_axis_{axis}_{endpoint}");
                        conn.execute_batch(&format!("DROP INDEX {name}; CREATE INDEX {name} ON {table}(scope_kind,artifact_id,branch,{axis}_{endpoint});"))?;
                    }
                }
            }
            conn.execute_batch("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,git_start,snapshot_start,edit_start,temporal_domain)
                VALUES('artifact','partial','main','n','work.card','n',0,0,1,1000000,'corpus');
                INSERT INTO edges(scope_kind,artifact_id,branch,from_id,to_id,edge_family,algo_provenance,confidence,confidence_tier,version_start,git_start,snapshot_start,edit_start,temporal_domain)
                VALUES('artifact','partial','main','n','n','depends_on','test',1,'extracted',0,0,1,1000000,'corpus');")?;
            Ok(())
        }).await.unwrap();
        let snapshot = |storage: SqliteStorage| async move {
            storage.conn.with_read(|conn| {
                let mut stmt = conn.prepare("SELECT 'index',name,sql FROM sqlite_master WHERE name GLOB 'idx_*_axis_*' UNION ALL SELECT 'node',uuid,temporal_domain FROM nodes UNION ALL SELECT 'edge',uuid,temporal_domain FROM edges ORDER BY 1,2")?;
                let rows = stmt.query_map((), |row| Ok((row.get::<_,String>(0)?,row.get::<_,String>(1)?,row.get::<_,String>(2)?)))?.collect::<Result<Vec<_>,_>>()?;
                Ok(rows)
            }).await.unwrap()
        };
        let before = snapshot(storage.clone()).await;
        storage
            .ensure_schema_inner(true)
            .await
            .expect_err("fault rolls back all endpoint replacements");
        drop(storage);
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .unwrap();
        assert_eq!(snapshot(storage.clone()).await, before);
        storage.ensure_schema().await.unwrap();
        let after = snapshot(storage.clone()).await;
        assert_eq!(
            after.iter().filter(|(kind, _, _)| kind == "index").count(),
            12
        );
        for (kind, _, sql) in &after {
            if kind == "index" {
                assert!(sql.ends_with("WHERE temporal_domain='corpus'"), "{sql}");
            }
        }
        assert_eq!(
            before
                .iter()
                .filter(|(kind, _, _)| kind != "index")
                .collect::<Vec<_>>(),
            after
                .iter()
                .filter(|(kind, _, _)| kind != "index")
                .collect::<Vec<_>>()
        );
        storage.ensure_schema().await.unwrap();
        assert_eq!(snapshot(storage.clone()).await, after);
        drop(storage);
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        assert_eq!(snapshot(storage).await, after);
    }

    #[tokio::test]
    async fn index_replacement_failure_restores_old_ddl_after_reopen() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch(SUPERSEDED_EDIT_INDEX_SQL)
            .await
            .expect("old indexes");
        storage
            .conn
            .execute_batch(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                 version_start, version_end, git_start, git_end, snapshot_start, snapshot_end,
                 edit_start, edit_end, temporal_domain)
             VALUES ('artifact', 'rollback', 'main', 'a', 'code.Function', 'a',
                 1, 2, 1, 2, 1, 2, 1000000, 2000000, 'corpus');
             INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id,
                 edge_family, algo_provenance, confidence, confidence_tier,
                 version_start, version_end, git_start, git_end, snapshot_start, snapshot_end,
                 edit_start, edit_end, temporal_domain)
             VALUES ('artifact', 'rollback', 'main', 'a', 'b', 'depends_on', 'test', 1,
                 'extracted', 1, 2, 1, 2, 1, 2, 1000000, 2000000, 'corpus');",
            )
            .await
            .expect("populated old-index queries");
        assert_populated_old_edit_indexes(&storage).await;
        let before = edit_index_schema(&storage).await;
        assert_eq!(before.len(), 3);
        let error = storage
            .ensure_schema_inner(true)
            .await
            .expect_err("failure after drops");
        assert!(
            error
                .to_string()
                .contains("hylla_test_index_replacement_fault"),
            "{error}"
        );
        drop(storage);

        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen after rollback");
        assert_eq!(
            edit_index_schema(&storage).await,
            before,
            "exact old DDL restored"
        );
        assert_populated_old_edit_indexes(&storage).await;
        storage.ensure_schema().await.expect("success control");
        assert_edit_read_indexes(&storage).await;
        assert_eq!(
            edit_index_schema(&storage)
                .await
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            [
                "idx_edges_closed_edit_v3",
                "idx_edges_into_edit_v2",
                "idx_nodes_closed_edit_v3"
            ],
        );
    }

    #[tokio::test]
    async fn closed_keyset_upgrade_replaces_v2_indexes_atomically() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch(
                "DROP INDEX idx_nodes_closed_edit_v3;
             DROP INDEX idx_edges_closed_edit_v3;
             CREATE INDEX idx_nodes_closed_edit_v2
                 ON nodes (scope_kind, artifact_id, branch, edit_end) WHERE edit_end IS NOT NULL;
             CREATE INDEX idx_edges_closed_edit_v2
                 ON edges (scope_kind, artifact_id, branch, edit_end) WHERE edit_end IS NOT NULL;",
            )
            .await
            .expect("v2 indexes");
        let before = edit_index_schema(&storage).await;
        assert_eq!(before.len(), 3);
        let error = storage
            .ensure_schema_inner(true)
            .await
            .expect_err("failure after v2 drops");
        assert!(
            error
                .to_string()
                .contains("hylla_test_index_replacement_fault"),
            "{error}"
        );
        drop(storage);

        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        assert_eq!(
            edit_index_schema(&storage).await,
            before,
            "exact v2 DDL restored"
        );
        storage.ensure_schema().await.expect("upgrade v2");
        assert_edit_read_indexes(&storage).await;
        assert_eq!(
            edit_index_schema(&storage)
                .await
                .iter()
                .map(|(name, _)| name.as_str())
                .collect::<Vec<_>>(),
            [
                "idx_edges_closed_edit_v3",
                "idx_edges_into_edit_v2",
                "idx_nodes_closed_edit_v3"
            ],
            "no competing v2 closed indexes remain",
        );
    }

    #[tokio::test]
    async fn span_rebuild_failure_preserves_superseded_edit_indexes() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch("DROP TABLE edges;")
            .await
            .expect("replace edges fixture");
        seed_legacy_edge(&storage, true).await;
        storage
            .conn
            .execute_batch(SUPERSEDED_EDIT_INDEX_SQL)
            .await
            .expect("old indexes");
        storage
            .conn
            .execute_batch(
                "CREATE VIEW rebuild_fault AS SELECT * FROM no_such_table;
             CREATE TABLE fault_probe (x);
             DROP TABLE fault_probe;
             CREATE TABLE fault_probe (x);",
            )
            .await
            .expect("DROP is allowed by the injected fault");
        let rename = storage
            .conn
            .execute("ALTER TABLE fault_probe RENAME TO fault_probe2", ())
            .await
            .expect_err("fault blocks RENAME after DROP");
        assert!(rename.to_string().contains("rebuild_fault"), "{rename}");
        storage
            .conn
            .execute_batch("DROP TABLE fault_probe;")
            .await
            .expect("remove probe");
        let before = edit_index_schema(&storage).await;
        let before_table = edges_table_sql(&storage).await;
        assert_eq!(before.len(), 3, "all superseded definitions exist");

        let error = storage
            .ensure_schema()
            .await
            .expect_err("span rebuild must fail");
        assert!(error.to_string().contains("rebuild_fault"), "{error}");
        assert_eq!(
            edit_index_schema(&storage).await,
            before,
            "exact old DDL, no new index"
        );
        assert_eq!(
            edges_table_sql(&storage).await,
            before_table,
            "table rebuild rolls back"
        );
        storage
            .conn
            .with_read(|conn| {
                assert!(
                    !conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = ?1)",
                        [EDGE_REBUILD_TABLE],
                        |row| row.get::<_, bool>(0),
                    )?,
                    "no scratch table survives rollback"
                );
                Ok(())
            })
            .await
            .expect("rollback schema");

        storage
            .conn
            .execute_batch("DROP VIEW rebuild_fault;")
            .await
            .expect("remove fault");
        storage.ensure_schema().await.expect("retry succeeds");
        assert_edit_read_indexes(&storage).await;
        assert_eq!(edit_index_schema(&storage).await.len(), 3);
    }

    #[tokio::test]
    async fn ensure_schema_adds_high_water_indexes_to_an_existing_database() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch(
                "DROP INDEX idx_nodes_high_water;
                 DROP INDEX idx_edges_high_water;
                 INSERT INTO nodes
                     (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end, git_start, git_end, snapshot_start, snapshot_end, edit_start, edit_end, temporal_domain)
                 VALUES ('artifact', 'history', 'main', 'n', 'code.Function', 'n', 4398046511104, 4398046511104, 17, 17, 37, 37, 1, 7, 'corpus');",
            )
            .await
            .expect("database without high-water indexes");
        drop(storage);

        let reopened = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        reopened.ensure_schema().await.expect("upgrade");
        assert_high_water_indexes(&reopened).await;
        reopened
            .conn
            .with_read(|conn| {
                assert_eq!(
                    crate::reads::scope_high_water(conn, "artifact", "history", "main", None)?,
                    hylla_model::Snapshot::new(7)
                );
                Ok(())
            })
            .await
            .expect("retained window survives upgrade");
        reopened.ensure_schema().await.expect("idempotent upgrade");
        assert_high_water_indexes(&reopened).await;
    }

    /// The open-window index as `ensure_schema` declares it, and each read of
    /// an identity's open row seeks through it, never the primary key's walk
    /// of every version.
    async fn assert_open_node_index(storage: &SqliteStorage) {
        storage
            .conn
            .with_read(|conn| {
                let ddl: String = conn.query_row(
                    "SELECT sql FROM sqlite_master
                     WHERE type = 'index' AND name = 'idx_nodes_open' AND tbl_name = 'nodes'",
                    (),
                    |row| row.get(0),
                )?;
                assert_eq!(
                    ddl,
                    "CREATE INDEX idx_nodes_open\n    ON nodes (scope_kind, artifact_id, branch, node_id) WHERE snapshot_end = 9223372036854775807 AND edit_end IS NULL"
                );
                let get_node = crate::reads::get_node_sql();
                for (name, sql) in [
                    ("open_cas_row", crate::apply::OPEN_CAS_ROW_SQL),
                    ("graft_open_carryforward", crate::apply::GRAFT_CARRYFORWARD_SQL),
                    ("close_open_node_window", crate::apply::OPEN_NODE_WINDOW_SQL),
                    ("get_node", get_node.as_str()),
                ] {
                    let plan = conn
                        .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))?
                        .query_map(("artifact", "history", "main", "n"), |row| {
                            row.get::<_, String>(3)
                        })?
                        .collect::<Result<Vec<_>, _>>()?;
                    assert!(
                        plan.iter().any(|step| step.starts_with("SEARCH nodes")
                            && step.contains("idx_nodes_open (")
                            && step.contains("node_id=?")),
                        "{name} must seek the open window alone: {plan:?}"
                    );
                }
                Ok(())
            })
            .await
            .expect("open-window index");
    }

    /// A file written before the open-window index gains it on open, and the
    /// reads it serves still answer the one open row of a long history.
    #[tokio::test]
    async fn ensure_schema_adds_the_open_node_index_to_an_existing_database() {
        const CLOSED: i64 = 40;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let mut seed = String::from("DROP INDEX idx_nodes_open;\n");
        for start in 1..=CLOSED {
            seed.push_str(&format!(
                "INSERT INTO nodes
                     (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end, git_start, git_end, snapshot_start, snapshot_end, edit_start, edit_end, temporal_domain)
                 VALUES ('artifact', 'history', 'main', 'n', 'work.column', 'n', 4398046511104, 4398046511104, 17, 17, 37, 37, {start}, {}, 'corpus');\n",
                start + 1
            ));
        }
        seed.push_str(&format!(
            "INSERT INTO nodes
                 (scope_kind, artifact_id, branch, node_id, kind, name, version_start, version_end, git_start, git_end, snapshot_start, snapshot_end, edit_start, edit_end, temporal_domain)
             VALUES ('artifact', 'history', 'main', 'n', 'work.column', 'n', 4398046511104, 9223372036854775807, 17, 9223372036854775807, 37, 9223372036854775807, {}, NULL, 'corpus');",
            CLOSED + 1
        ));
        storage
            .conn
            .execute_batch(&seed)
            .await
            .expect("a database without the open-window index");
        drop(storage);

        let reopened = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        reopened.ensure_schema().await.expect("upgrade");
        assert_open_node_index(&reopened).await;
        reopened
            .conn
            .with_read(|conn| {
                let mut statement = conn.prepare(crate::apply::OPEN_NODE_WINDOW_SQL)?;
                let starts = statement
                    .query_map(("artifact", "history", "main", "n"), |row| {
                        row.get::<_, i64>(0)
                    })?
                    .collect::<Result<Vec<_>, _>>()?;
                assert_eq!(
                    starts,
                    [CLOSED + 1],
                    "the one open window, through the index"
                );
                Ok(())
            })
            .await
            .expect("the open row survives the upgrade");
        reopened.ensure_schema().await.expect("idempotent upgrade");
        assert_open_node_index(&reopened).await;
    }

    #[tokio::test]
    async fn fresh_receipt_routes_are_keyed_by_the_projection_edit_clock() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("idempotent work schema");
        storage.conn.with_conn(|conn| {
            for edit in [1_000_000_i64, 2_000_000] {
                conn.execute(
                    "INSERT INTO work_receipt_routes
                     (scope_kind,artifact_id,branch,node_id,version_start,recipient)
                     VALUES ('artifact','hylla.work','main','hylla.work@main/receipt/r',?1,'orch')",
                    [edit],
                )?;
            }
            let mut stmt = conn.prepare(
                "SELECT version_start FROM work_receipt_routes ORDER BY version_start",
            )?;
            let edits = stmt.query_map([], |row| row.get::<_, i64>(0))?
                .collect::<Result<Vec<_>, _>>()?;
            assert_eq!(edits, vec![1_000_000, 2_000_000]);
            assert!(conn.execute(
                "INSERT INTO work_receipt_routes
                 (scope_kind,artifact_id,branch,node_id,version_start,recipient)
                 VALUES ('artifact','hylla.work','main','hylla.work@main/receipt/r',1000000,'other')",
                [],
            ).is_err(), "one route per receipt edit, independent of recipient");
            Ok(())
        }).await.expect("projection edit keys");
    }

    #[tokio::test]
    async fn receipt_projection_schema_invalidates_on_graph_mutation() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        storage.ensure_schema().await.expect("idempotent schema");
        storage.conn.with_conn(|conn| {
            conn.execute(
                "INSERT INTO work_receipt_projection_state (scope_kind,artifact_id,branch,generation,validated_generation) VALUES ('artifact','hylla.work','main',0,0)",
                [],
            )?;
            conn.execute_batch(
                "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,git_start,git_end,snapshot_start,snapshot_end,edit_start,content,temporal_domain)
                 VALUES ('artifact','hylla.work','main','hylla.work@main/receipt/r','work.receipt','r',4398046511104,9223372036854775807,17,9223372036854775807,37,9223372036854775807,1000000,'{}','work_edit');"
            )?;
            let state: (i64, Option<i64>) = conn.query_row(
                "SELECT generation,validated_generation FROM work_receipt_projection_state WHERE artifact_id='hylla.work' AND branch='main'",
                [], |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(state, (1, None));
            conn.execute("UPDATE work_receipt_projection_state SET validated_generation=generation", [])?;
            for index in 0..32 {
                conn.execute("INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,git_start,git_end,snapshot_start,snapshot_end,edit_start,content,temporal_domain) VALUES ('artifact','hylla.work','main',?,'work.comment','comment',4398046511104,9223372036854775807,17,9223372036854775807,37,9223372036854775807,1000000,'{}','work_edit')", [format!("ordinary-{index}")])?;
                conn.execute("UPDATE nodes SET content='moved' WHERE node_id=?", [format!("ordinary-{index}")])?;
            }
            let unchanged: (i64, Option<i64>) = conn.query_row(
                "SELECT generation,validated_generation FROM work_receipt_projection_state WHERE artifact_id='hylla.work' AND branch='main'",
                [], |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(unchanged, (1, Some(1)), "ordinary writes preserve readiness");
            let tx = conn.transaction()?;
            tx.execute("UPDATE nodes SET content='changed' WHERE node_id='hylla.work@main/receipt/r'", [])?;
            tx.rollback()?;
            let state: (i64, Option<i64>) = conn.query_row(
                "SELECT generation,validated_generation FROM work_receipt_projection_state WHERE artifact_id='hylla.work' AND branch='main'",
                [], |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(state, (1, Some(1)), "rollback restores projection readiness");
            for (sql, expected) in [
                ("UPDATE nodes SET content='changed' WHERE node_id='hylla.work@main/receipt/r'", 2),
                ("INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end,git_start,git_end,snapshot_start,snapshot_end,edit_start,temporal_domain) VALUES ('artifact','hylla.work','main','hylla.work@main/receipt/r','hylla.work@main/card/c','depends_on','receipt_of','fixture',1,'extracted',4398046511104,9223372036854775807,17,9223372036854775807,37,9223372036854775807,1000000,'work_edit')", 3),
                ("UPDATE edges SET confidence=0.5 WHERE relation_kind='receipt_of'", 4),
                ("DELETE FROM edges WHERE relation_kind='receipt_of'", 5),
                ("DELETE FROM nodes WHERE node_id='hylla.work@main/receipt/r'", 6),
            ] {
                conn.execute("UPDATE work_receipt_projection_state SET validated_generation=generation", [])?;
                conn.execute(sql, [])?;
                let state: (i64, Option<i64>) = conn.query_row(
                    "SELECT generation,validated_generation FROM work_receipt_projection_state WHERE artifact_id='hylla.work' AND branch='main'",
                    [], |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                assert_eq!(state, (expected, None), "{sql}");
            }
            Ok(())
        }).await.expect("projection invalidation");
    }

    #[tokio::test]
    async fn addressed_projection_tracks_item_kind_scope_and_trigger_repair() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        storage.conn.with_conn(|conn| {
            conn.execute_batch("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,git_start,git_end,snapshot_start,snapshot_end,edit_start,content,temporal_domain) VALUES('artifact','hylla.work','main','item','work.receipt','item',4398046511104,9223372036854775807,17,9223372036854775807,37,9223372036854775807,1000000,'{}','work_edit');")?;
            for (sql,branches) in [
                ("UPDATE nodes SET kind='work.comment' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET kind='work.receipt' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET kind='work.question' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET kind='work.answer' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET content='answer changed' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET kind='work.card' WHERE node_id='item'",vec!["main"]),
                ("DELETE FROM nodes WHERE node_id='item'",vec!["main"]),
            ] {
                conn.execute("DELETE FROM work_addressed_projection_state",[])?;
                if sql.starts_with("DELETE FROM nodes") {
                    assert!(conn.execute("UPDATE nodes SET branch='other' WHERE node_id='item'", []).is_err());
                    let unchanged: bool = conn.query_row("SELECT branch='main' FROM nodes WHERE node_id='item'", [], |row| row.get(0))?;
                    assert!(unchanged, "a refused scope change must retain the source");
                    let invalidations: i64 = conn.query_row("SELECT count(*) FROM work_addressed_projection_state", [], |row| row.get(0))?;
                    assert_eq!(invalidations, 0, "a refused scope change must not invalidate projections");
                }
                conn.execute(sql,[])?;
                let actual=conn.prepare("SELECT branch FROM work_addressed_projection_state ORDER BY branch")?.query_map([],|row|row.get::<_,String>(0))?.collect::<Result<Vec<_>,_>>()?;
                assert_eq!(actual,branches,"{sql}");
            }
            Ok(())
        }).await.expect("invalidation");
        for action in ["INSERT", "UPDATE", "DELETE"] {
            storage
                .conn
                .with_conn(move |conn| {
                    conn.execute_batch("INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation,validated_generation) VALUES('artifact','hylla.work','main',41,41) ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET generation=41,validated_generation=41;")?;
                    conn.execute_batch(&format!("DROP TRIGGER work_addressed_nodes_{action}"))?;
                    Ok(())
                })
                .await
                .expect("drop owned");
            storage.ensure_work_receipt_schema().await.expect("repair");
            storage.conn.with_read(move |conn| {
                let present:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='trigger' AND name=?)",[format!("work_addressed_nodes_{action}")],|row|row.get(0))?;
                assert!(present);
                let (generation, validated): (i64, Option<i64>) = conn.query_row("SELECT generation,validated_generation FROM work_addressed_projection_state WHERE scope_kind='artifact' AND artifact_id='hylla.work' AND branch='main'", [], |row| Ok((row.get(0)?, row.get(1)?)))?;
                assert!(generation > 41, "repair must invalidate cached source generations");
                assert_eq!(validated, None, "repair must invalidate stale ready metadata");
                Ok(())
            }).await.expect("restored");
        }
    }

    #[tokio::test]
    async fn receipt_projection_relevance_tracks_old_new_sources_and_scopes() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        storage.conn.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,git_start,git_end,snapshot_start,snapshot_end,edit_start,content,temporal_domain)
                 VALUES ('artifact','hylla.work','main','source','work.comment','source',4398046511104,9223372036854775807,17,9223372036854775807,37,9223372036854775807,1000000,'{}','work_edit');
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,version_start,version_end,git_start,git_end,snapshot_start,snapshot_end,edit_start,temporal_domain)
                 VALUES ('artifact','hylla.work','main','source','target','depends_on','on','fixture',1,'extracted',4398046511104,9223372036854775807,17,9223372036854775807,37,9223372036854775807,1000000,'work_edit');"
            )?;
            for sql in [
                "UPDATE nodes SET branch='other' WHERE node_id='source'",
                "UPDATE edges SET branch='other'",
            ] {
                conn.execute("DELETE FROM work_receipt_projection_state", [])?;
                assert!(conn.execute(sql, []).is_err(), "foreign WORK branch must refuse: {sql}");
                let sources: i64 = conn.query_row("SELECT count(*) FROM nodes WHERE node_id='source' AND branch='main'", [], |row| row.get(0))?;
                let edges: i64 = conn.query_row("SELECT count(*) FROM edges WHERE from_id='source' AND branch='main'", [], |row| row.get(0))?;
                assert_eq!((sources, edges), (1, 1), "refusal must retain both sources");
                let invalidations: i64 = conn.query_row("SELECT count(*) FROM work_receipt_projection_state", [], |row| row.get(0))?;
                assert_eq!(invalidations, 0, "refusal must not invalidate projections");
            }
            for (sql, branches) in [
                ("UPDATE nodes SET kind='work.receipt' WHERE node_id='source'", vec!["main"]),
                ("UPDATE nodes SET kind='work.comment' WHERE node_id='source'", vec!["main"]),
                ("UPDATE edges SET relation_kind='receipt_of'", vec!["main"]),
                ("UPDATE nodes SET content='changed' WHERE node_id='source'", vec!["main"]),
                ("UPDATE edges SET relation_kind='on'", vec!["main"]),
                ("UPDATE edges SET relation_kind='receipt_of'", vec!["main"]),
                ("DELETE FROM nodes WHERE node_id='source'", vec!["main"]),
                ("INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,version_start,version_end,git_start,git_end,snapshot_start,snapshot_end,edit_start,content,temporal_domain) VALUES ('artifact','hylla.work','main','source','work.comment','source',4398046511104,9223372036854775807,17,9223372036854775807,37,9223372036854775807,1000000,'{}','work_edit')", vec!["main"]),
            ] {
                conn.execute("DELETE FROM work_receipt_projection_state", [])?;
                conn.execute(sql, [])?;
                let mut statement = conn.prepare("SELECT branch,generation,validated_generation FROM work_receipt_projection_state ORDER BY branch")?;
                let actual = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?, row.get::<_, Option<i64>>(2)?)))?.collect::<Result<Vec<_>, _>>()?;
                let expected: Vec<_> = branches.into_iter().map(|branch| (branch.to_owned(), 1, None)).collect();
                assert_eq!(actual, expected, "{sql}");
            }
            Ok(())
        }).await.expect("relevance and scope controls");
    }

    #[tokio::test]
    async fn receipt_projection_schema_repairs_each_missing_trigger() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        for table in ["nodes", "edges"] {
            for action in ["INSERT", "UPDATE", "DELETE"] {
                let name = format!("work_receipt_{table}_{action}");
                let dropped = name.clone();
                storage
                    .conn
                    .with_conn(move |conn| {
                        conn.execute_batch(&format!("DROP TRIGGER {dropped}"))?;
                        Ok(())
                    })
                    .await
                    .expect("drop owned trigger");
                storage.conn.with_conn(|conn| {
                    conn.execute("INSERT INTO work_receipt_projection_state (scope_kind,artifact_id,branch,generation,validated_generation) VALUES ('artifact','hylla.work','main',1,1) ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET validated_generation=generation", [])?;
                    Ok(())
                }).await.expect("seed readiness");
                storage
                    .ensure_work_receipt_schema()
                    .await
                    .expect("repair schema");
                storage.conn.with_read(move |conn| {
                    let present: bool = conn.query_row(
                        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='trigger' AND name=?)",
                        [&name], |row| row.get(0),
                    )?;
                    assert!(present, "missing trigger must be restored");
                    let ready: bool = conn.query_row("SELECT validated_generation=generation FROM work_receipt_projection_state WHERE artifact_id='hylla.work' AND branch='main'", [], |row| Ok(row.get::<_, Option<bool>>(0)?.unwrap_or(false)))?;
                    assert!(!ready, "a gap in source tracking requires revalidation");
                    Ok(())
                }).await.expect("verify repair");
            }
        }
    }

    #[tokio::test]
    async fn corpus_schema_does_not_create_receipt_projection() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage.conn.with_read(|conn| {
            let present: bool = conn.query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name LIKE 'work_receipt_%' OR name LIKE 'work_addressed_%' OR name IN ('idx_work_receipt_recipient','idx_work_addressed_recipient','idx_work_card_open_place','idx_work_card_live','idx_work_on_into','idx_work_answers_into','idx_work_requests'))",
                [], |row| row.get(0),
            )?;
            assert!(!present, "corpus schema must not acquire Work projection objects");
            Ok(())
        }).await.expect("corpus objects");
    }

    #[tokio::test]
    async fn schema_creates_core_and_checkpoint_tables() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
            let sql = naming_checkpoint_columns(sql);
            let error = storage
                .conn
                .execute(&sql, ())
                .await
                .expect_err("constraint accepted invalid row");
            assert!(
                error.to_string().contains("CHECK constraint failed"),
                "refused for another reason than a CHECK: {error} in {sql}"
            );
        }
        // The control: the same statement shape with valid values lands.
        storage
            .conn
            .execute(
                &naming_checkpoint_columns(
                    "INSERT INTO ingest_checkpoints VALUES (
                        'z', 'main', 2000000, 1000000,
                        0, NULL, NULL, NULL, NULL, NULL,
                        'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                        'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                        'applied', 1, x'01', 0, 0, 0, 0, 0, 0, NULL
                    )",
                ),
                (),
            )
            .await
            .expect("a valid checkpoint row lands");
    }

    /// `sql`, a positional checkpoint insert, with the columns its values fill
    /// named, so a column the table gains later takes its default rather than
    /// failing every such insert for a reason the test does not mean.
    ///
    /// Every checkpoint carries the exact provenance of its candidate; these rows
    /// carry a valid first-ingest one, since what they test is the other columns.
    fn naming_checkpoint_columns(sql: &str) -> String {
        const POSITIONAL: &str = "INSERT INTO ingest_checkpoints VALUES";
        let tuple = sql
            .strip_prefix(POSITIONAL)
            .unwrap_or_else(|| panic!("{sql}"));
        let request = hylla_storage::IngestPositionRequest {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            release: None,
            git: hylla_storage::IngestGit::Gitless,
        };
        let provenance = hylla_storage::IngestProducerState::FreshScope
            .resolve(&request)
            .expect("first ingest provenance");
        let provenance = serde_json::to_string(&provenance).expect("provenance JSON");
        format!(
            "INSERT INTO ingest_checkpoints (
                artifact_id, branch, candidate_snapshot, base_snapshot,
                publication_mapping_present, publication_mapping_snapshot,
                publication_mapping_version, publication_mapping_scheme,
                publication_mapping_label, publication_mapping_git_hash,
                request_digest, write_digest, state, payload_version, receipt_seed,
                nodes_written, edges_written, windows_closed, files_evicted,
                embeddings_written, embeddings_rejected_over_cap, result_receipt,
                ingest_provenance
            ) SELECT *, '{}' FROM (VALUES {tuple})",
            provenance.replace('\'', "''")
        )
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
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");

        // Only the six `publication_mapping_*` columns vary; everything else is
        // a valid `applied` checkpoint at candidate 2000000.
        let row = |id: &str, mapping: &str| {
            naming_checkpoint_columns(&format!(
                "INSERT INTO ingest_checkpoints VALUES (
                    '{id}', 'main', 2000000, 1000000, {mapping},
                    'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                    'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                    'applied', 1, x'01', 0, 0, 0, 0, 0, 0, NULL
                )"
            ))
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
    /// [`SqliteStorage`]'s inherent `ensure_schema` via plain dot-syntax
    /// (`storage.ensure_schema()`, exactly how a call site with only
    /// `SqliteStorage` — not `dyn Storage`/`impl Storage` — in scope resolves
    /// the call) must ALSO create `nodes_fts`. If a future change reverted
    /// this inherent method back to core-tables-only DDL (the historical bug
    /// this whole module exists to fix), this test — unlike a test that goes
    /// through `<SqliteStorage as Storage>::ensure_schema`'s UFCS, which
    /// redundantly reruns the search/vector DDL regardless of what the
    /// inherent method does — would fail, because it exercises exactly the
    /// dot-syntax call path the bug lived in.
    #[tokio::test]
    async fn inherent_dot_syntax_ensure_schema_also_creates_the_fts_table() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
    /// [`SqliteStorage::ensure_schema`] runs — i.e. `ensure_enrichment_columns`
    /// backfills the just-added columns from `enrichment_json`, not merely
    /// `ALTER`s them into existence NULL. Without the backfill this row stays
    /// permanently invisible to the promoted-column filter (it never
    /// re-upserts at the same `version_start`).
    #[tokio::test]
    async fn ensure_schema_backfills_promoted_columns_on_upgrade() {
        use hylla_model::{Enrichment, EnrichmentStatus};

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");

        // Authored current-axis corpus fixture without the promoted columns.
        // Its declared domain is fixture input, not a guess for historical files.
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
                    version_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    git_start INTEGER NOT NULL,
                    git_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    snapshot_start INTEGER NOT NULL,
                    snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    temporal_domain TEXT NOT NULL DEFAULT 'corpus' CHECK (temporal_domain IN ('corpus', 'work_edit')),
                    edit_start INTEGER NOT NULL,
                    edit_end INTEGER,
                    enrichment_json TEXT,
                    content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, edit_start)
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
                     version_start, git_start, snapshot_start, edit_start, enrichment_json)
                 VALUES ('artifact', 'a', 'main', 'n1', 'code.Function', 'f',
                     1, 1, 1, 1, ?1)",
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
    /// [`SqliteStorage::ensure_schema`] adds the column additively, and its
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

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");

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
                    version_start INTEGER NOT NULL, version_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    git_start INTEGER NOT NULL, git_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    snapshot_start INTEGER NOT NULL, snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    temporal_domain TEXT NOT NULL DEFAULT 'corpus' CHECK (temporal_domain IN ('corpus', 'work_edit')),
                    edit_start INTEGER NOT NULL, edit_end INTEGER,
                    enrichment_json TEXT, content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, edit_start)
                );
                CREATE TABLE edges (
                    scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                    from_id TEXT NOT NULL, to_id TEXT NOT NULL, edge_family TEXT NOT NULL,
                    relation_kind TEXT NOT NULL DEFAULT '', algo_provenance TEXT NOT NULL,
                    confidence REAL NOT NULL, confidence_tier TEXT NOT NULL,
                    version_start INTEGER NOT NULL, version_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    git_start INTEGER NOT NULL, git_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    snapshot_start INTEGER NOT NULL, snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    temporal_domain TEXT NOT NULL DEFAULT 'corpus' CHECK (temporal_domain IN ('corpus', 'work_edit')),
                    edit_start INTEGER NOT NULL, edit_end INTEGER,
                    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, edit_start)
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
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, git_start, snapshot_start, edit_start)
                 VALUES ('artifact', ?1, 'main', ?2, 'code.Function', 'f', 1, 1, 1, 1)",
                ("github.com/me/foo", node_id.as_str()),
            )
            .await
            .expect("seed legacy artifact node");
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, git_start, snapshot_start, edit_start)
                 VALUES ('corpus', '', '', ?1, 'concept.Concept', 'c', 1, 1, 1, 1)",
                [corpus_id.as_str()],
            )
            .await
            .expect("seed legacy corpus node");
        storage
            .conn
            .execute(
                "INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                    relation_kind, algo_provenance, confidence, confidence_tier, version_start, git_start, snapshot_start, edit_start)
                 VALUES ('artifact', ?1, 'main', ?2, ?3, 'depends_on', 'imports', 'ts@0.1.0', 0.9, 'EXTRACTED', 1, 1, 1, 1)",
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
    /// [`SqliteStorage::ensure_schema`] runs [`ensure_embedding_rejected_column`]'s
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

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");

        let artifact = ArtifactRef::new("github.com/me/foo", "main").expect("valid ref");
        let node_id = NodeIdBuilder::new(&artifact).segment("f").build();

        // Authored current-axis corpus fixture without embedding_rejected.
        // The fixture declares its domain; no historical domain is inferred.
        storage
            .conn
            .execute_batch(
                r#"
                CREATE TABLE nodes (
                    scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                    node_id TEXT NOT NULL, kind TEXT NOT NULL, name TEXT NOT NULL,
                    file_path TEXT, locator_json TEXT,
                    version_start INTEGER NOT NULL, version_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    git_start INTEGER NOT NULL, git_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    snapshot_start INTEGER NOT NULL, snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    temporal_domain TEXT NOT NULL DEFAULT 'corpus' CHECK (temporal_domain IN ('corpus', 'work_edit')),
                    edit_start INTEGER NOT NULL, edit_end INTEGER,
                    enrichment_json TEXT, content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, edit_start)
                );
                "#,
            )
            .await
            .expect("seed pre-embedding_rejected nodes table");

        // A legacy row with the adapter's real tokens (lowercase scope_kind).
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, git_start, snapshot_start, edit_start)
                 VALUES ('artifact', ?1, 'main', ?2, 'code.Function', 'f', 1, 1, 1, 1)",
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

    /// A database from before the structural-only label (DL-320 item 4): both
    /// tables gain the column, every legacy row reads unlabelled (each came
    /// from an ingest that embedded or refused), and the added column refuses
    /// a value no writer makes exactly as a fresh table's does.
    #[tokio::test]
    async fn ensure_schema_adds_structural_only_columns_and_legacy_rows_read_unlabelled() {
        use std::num::NonZeroU32;

        use hylla_model::{ArtifactRef, NodeIdBuilder, NodeQuery, Scope};

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        let artifact = ArtifactRef::new("github.com/me/foo", "main").expect("valid ref");
        let node_id = NodeIdBuilder::new(&artifact).segment("f").build();
        storage
            .conn
            .execute_batch(
                r#"
                CREATE TABLE artifacts (
                    artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                    display_name TEXT NOT NULL, latest_version INTEGER NOT NULL,
                    split_label_json TEXT,
                    PRIMARY KEY (artifact_id, branch)
                );
                CREATE TABLE nodes (
                    scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                    node_id TEXT NOT NULL, kind TEXT NOT NULL, name TEXT NOT NULL,
                    file_path TEXT, locator_json TEXT,
                    version_start INTEGER NOT NULL, version_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    git_start INTEGER NOT NULL, git_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    snapshot_start INTEGER NOT NULL, snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807,
                    temporal_domain TEXT NOT NULL DEFAULT 'corpus' CHECK (temporal_domain IN ('corpus', 'work_edit')),
                    edit_start INTEGER NOT NULL, edit_end INTEGER,
                    enrichment_json TEXT, content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, edit_start)
                );
                INSERT INTO artifacts (artifact_id, branch, display_name, latest_version)
                    VALUES ('github.com/me/foo', 'main', 'foo', 1000000);
                "#,
            )
            .await
            .expect("seed pre-label tables");
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, git_start, snapshot_start, edit_start)
                 VALUES ('artifact', ?1, 'main', ?2, 'code.Function', 'f', 1000000, 1, 1, 1000000)",
                ("github.com/me/foo", node_id.as_str()),
            )
            .await
            .expect("seed legacy node");

        storage
            .ensure_schema()
            .await
            .expect("ensure_schema upgrade");
        storage
            .ensure_schema()
            .await
            .expect("a second open finds the columns and adds nothing");

        let page = storage
            .nodes_page(
                NodeQuery {
                    scope: Some(Scope::Artifact(artifact.clone())),
                    ..Default::default()
                },
                NonZeroU32::new(16).expect("non-zero"),
                None,
            )
            .await
            .expect("read legacy node");
        let node = page
            .items
            .iter()
            .find(|n| n.core.id == node_id)
            .expect("legacy node hydrates");
        assert!(!node.core.structural_only, "a legacy node is unlabelled");
        assert!(
            !storage
                .get_artifact(&artifact)
                .await
                .expect("legacy artifact")
                .structural_only,
            "a legacy artifact is unlabelled"
        );

        for table in ["nodes", "artifacts"] {
            storage
                .conn
                .execute(&format!("UPDATE {table} SET structural_only = 2"), ())
                .await
                .expect_err("the added column refuses a value no writer makes");
        }
    }

    /// Authored corpus fixture with current axes but no span columns.
    /// Its declared domain isolates the span migration from pre-axis refusal.
    const PRE_SPAN_EDGES_SQL: &str = r#"
        CREATE TABLE edges (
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
            version_end INTEGER NOT NULL DEFAULT 9223372036854775807,
            git_start INTEGER NOT NULL,
            git_end INTEGER NOT NULL DEFAULT 9223372036854775807,
            snapshot_start INTEGER NOT NULL,
            snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807,
            temporal_domain TEXT NOT NULL DEFAULT 'corpus' CHECK (temporal_domain IN ('corpus', 'work_edit')),
            edit_start INTEGER NOT NULL,
            edit_end INTEGER,
            PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, edit_start)
        );
        CREATE INDEX idx_edges_identity
            ON edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind);
        CREATE INDEX idx_edges_open_by_to
            ON edges (scope_kind, artifact_id, branch, to_id)
            WHERE snapshot_end = 9223372036854775807;
    "#;

    /// The span columns as the additive migration left them on such a table.
    const SPAN_COLUMNS_ALTER_SQL: &str = r#"
        ALTER TABLE edges ADD COLUMN span_ordinal INTEGER;
        ALTER TABLE edges ADD COLUMN span_start INTEGER;
        ALTER TABLE edges ADD COLUMN span_end INTEGER;
    "#;

    struct LegacyEdge {
        artifact: hylla_model::ArtifactRef,
        from_id: String,
        to_id: String,
    }

    async fn seed_legacy_edge(storage: &SqliteStorage, with_span_columns: bool) -> LegacyEdge {
        use hylla_model::{ArtifactRef, NodeIdBuilder};

        storage
            .conn
            .execute_batch(PRE_SPAN_EDGES_SQL)
            .await
            .expect("seed pre-span edges");
        if with_span_columns {
            storage
                .conn
                .execute_batch(SPAN_COLUMNS_ALTER_SQL)
                .await
                .expect("add span columns the additive way");
        }
        let artifact = ArtifactRef::new("github.com/me/foo", "main").expect("valid ref");
        let from_id = NodeIdBuilder::new(&artifact).segment("n1").build();
        let to_id = NodeIdBuilder::new(&artifact).segment("n2").build();
        storage
            .conn
            .execute(
                "INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                    relation_kind, algo_provenance, confidence, confidence_tier, version_start, git_start, snapshot_start, edit_start)
                 VALUES ('artifact', ?1, 'main', ?2, ?3, 'depends_on', 'imports', 'ts@0.1.0', 0.9, 'EXTRACTED', 1, 1, 1, 1)",
                ("github.com/me/foo", from_id.as_str(), to_id.as_str()),
            )
            .await
            .expect("seed legacy edge");
        LegacyEdge {
            artifact,
            from_id: from_id.as_str().to_owned(),
            to_id: to_id.as_str().to_owned(),
        }
    }

    async fn edges_table_sql(storage: &SqliteStorage) -> String {
        let mut rows = storage
            .conn
            .query(
                "SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'edges'",
                (),
            )
            .await
            .expect("query sqlite_master");
        rows.next()
            .await
            .expect("row fetch")
            .expect("edges table")
            .get(0)
            .expect("sql")
    }

    async fn edge_index_names(storage: &SqliteStorage) -> Vec<String> {
        let mut rows = storage
            .conn
            .query(
                "SELECT name FROM sqlite_master
                 WHERE type = 'index' AND tbl_name = 'edges' AND sql IS NOT NULL ORDER BY name",
                (),
            )
            .await
            .expect("query indexes");
        let mut names = Vec::new();
        while let Some(row) = rows.next().await.expect("index row") {
            names.push(row.get::<String>(0).expect("index name"));
        }
        names
    }

    /// Every `edges` object in `sqlite_master`, plus anything named after the
    /// rebuild scratch table, so "left as it was" covers indexes, triggers and
    /// a leaked scratch table rather than one table's SQL.
    async fn edges_schema(storage: &SqliteStorage) -> Vec<(String, String, String)> {
        let mut rows = storage
            .conn
            .query(
                "SELECT type, name, COALESCE(sql, '') FROM sqlite_master
                 WHERE name IN ('edges', ?1) OR tbl_name IN ('edges', ?1)
                 ORDER BY type, name",
                [EDGE_REBUILD_TABLE],
            )
            .await
            .expect("query sqlite_master");
        let mut objects = Vec::new();
        while let Some(row) = rows.next().await.expect("schema row") {
            objects.push((
                row.get::<String>(0).expect("type"),
                row.get::<String>(1).expect("name"),
                row.get::<String>(2).expect("sql"),
            ));
        }
        objects
    }

    /// What a refused or failed rebuild leaves of `schema`: everything but the
    /// redundant identity index, which the open drops before it tries the
    /// rebuild, so no rollback of the rebuild brings it back.
    fn without_identity_index(
        mut schema: Vec<(String, String, String)>,
    ) -> Vec<(String, String, String)> {
        let held = schema.len();
        schema.retain(|(_, name, _)| name != "idx_edges_identity");
        assert_eq!(
            schema.len() + 1,
            held,
            "the legacy fixture holds the identity index"
        );
        schema
    }

    /// A partial span with the legacy edge's endpoints, differing only in
    /// `version_start` so no key collides.
    async fn insert_partial_span(
        storage: &SqliteStorage,
        edge: &LegacyEdge,
    ) -> Result<(), SqliteError> {
        storage
            .conn
            .execute(
                "INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                    relation_kind, algo_provenance, confidence, confidence_tier, version_start,
                    git_start, snapshot_start, edit_start, span_ordinal, span_start, span_end)
                 VALUES ('artifact', ?1, 'main', ?2, ?3, 'depends_on', 'imports', 'ts@0.1.0', 0.9,
                    'EXTRACTED', 2, 2, 2, 2, 0, 0, NULL)",
                (
                    "github.com/me/foo",
                    edge.from_id.as_str(),
                    edge.to_id.as_str(),
                ),
            )
            .await
    }

    async fn hydrated_edges(storage: &SqliteStorage, edge: &LegacyEdge) -> Vec<hylla_model::Edge> {
        use hylla_model::{EdgeQuery, Scope};
        storage
            .edges_page(
                EdgeQuery {
                    scope: Some(Scope::Artifact(edge.artifact.clone())),
                    ..Default::default()
                },
                std::num::NonZeroU32::new(16).expect("non-zero"),
                None,
            )
            .await
            .expect("read edges")
            .items
    }

    /// A pre-span database gains the span CHECK on open: its edge survives with
    /// its indexes, a partial span is refused on write, and reopening is a no-op.
    #[tokio::test]
    async fn pre_span_edges_table_is_rebuilt_with_the_span_check() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        let edge = seed_legacy_edge(&storage, false).await;
        assert!(
            !edges_table_sql(&storage)
                .await
                .contains(EDGE_SPAN_CHECK_SQL)
        );

        storage.ensure_schema().await.expect("upgrade");
        assert_high_water_indexes(&storage).await;

        assert!(
            edges_table_sql(&storage)
                .await
                .contains(EDGE_SPAN_CHECK_SQL)
        );
        assert_eq!(
            edge_index_names(&storage).await,
            [
                "idx_edges_axis_git_end",
                "idx_edges_axis_git_start",
                "idx_edges_axis_snapshot_end",
                "idx_edges_axis_snapshot_start",
                "idx_edges_axis_version_end",
                "idx_edges_axis_version_start",
                "idx_edges_closed_edit_v3",
                "idx_edges_high_water",
                "idx_edges_into_edit_v2",
                "idx_edges_open_by_to",
                "idx_edges_opened"
            ],
            "the legacy index survives and temporal read indexes are added after rebuild"
        );
        let edges = hydrated_edges(&storage, &edge).await;
        assert_eq!(edges.len(), 1, "legacy edge survives the rebuild");
        // Every value lands in the column it came from: the copy names its
        // columns, so a positional copy would reverse the edge in silence.
        assert_eq!(edges[0].from.as_str(), edge.from_id);
        assert_eq!(edges[0].to.as_str(), edge.to_id);
        assert_eq!(edges[0].relation_kind.as_deref(), Some("imports"));
        assert_eq!(edges[0].algo_provenance.as_str(), "ts@0.1.0");
        assert_eq!(edges[0].span, None);
        assert!(
            insert_partial_span(&storage, &edge).await.is_err(),
            "rebuilt table refuses a partial span"
        );
        let rebuilt = edges_schema(&storage).await;

        storage.ensure_schema().await.expect("idempotent reopen");
        assert_eq!(
            edges_schema(&storage).await,
            rebuilt,
            "a second open rebuilds nothing"
        );
        assert_eq!(hydrated_edges(&storage, &edge).await.len(), 1);
    }

    /// A partial span already stored cannot be carried into the checked table:
    /// the open fails naming the row, and the legacy table is left as it was.
    #[tokio::test]
    async fn pre_span_edges_rebuild_refuses_a_stored_partial_span() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        let edge = seed_legacy_edge(&storage, true).await;
        insert_partial_span(&storage, &edge)
            .await
            .expect("legacy table has no CHECK to stop it");
        let before = without_identity_index(edges_schema(&storage).await);

        let err = storage
            .ensure_schema()
            .await
            .expect_err("partial span must refuse the rebuild");
        let SqliteError::CorruptRow(detail) = &err else {
            panic!("expected CorruptRow, got {err:?}");
        };
        assert!(detail.contains(&edge.from_id), "names the row: {detail}");
        assert!(
            detail.contains("version_start=2"),
            "names the row: {detail}"
        );

        assert_eq!(edges_schema(&storage).await, before, "schema untouched");
        let mut rows = storage
            .conn
            .query("SELECT COUNT(*) FROM edges", ())
            .await
            .expect("count");
        let count: i64 = rows
            .next()
            .await
            .expect("row")
            .expect("count row")
            .get(0)
            .expect("count");
        assert_eq!(count, 2, "no row lost");
    }

    /// A column the checked table does not declare would be lost by the copy,
    /// so the rebuild refuses naming it and leaves the table as it was.
    #[tokio::test]
    async fn pre_span_edges_rebuild_refuses_an_undeclared_column() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        seed_legacy_edge(&storage, true).await;
        storage
            .conn
            .execute("ALTER TABLE edges ADD COLUMN stray_note TEXT", ())
            .await
            .expect("add stray column");
        let before = without_identity_index(edges_schema(&storage).await);

        let err = storage
            .ensure_schema()
            .await
            .expect_err("stray column must refuse the rebuild");
        let SqliteError::CorruptRow(detail) = &err else {
            panic!("expected CorruptRow, got {err:?}");
        };
        assert!(detail.contains("stray_note"), "names the column: {detail}");
        assert_eq!(
            edges_schema(&storage).await,
            before,
            "schema untouched, scratch table rolled back"
        );
    }

    /// A fault after the old table is dropped rolls the whole rebuild back, and
    /// the next open of the same file completes it.
    #[tokio::test]
    async fn pre_span_edges_rebuild_survives_a_fault_mid_rebuild() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let edge = {
            let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
                .await
                .expect("open");
            let edge = seed_legacy_edge(&storage, true).await;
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
            // Control on the instrument: the planted view lets DROP TABLE through
            // and fails RENAME, so the rebuild faults after its DROP.
            storage
                .conn
                .execute_batch("CREATE TABLE fault_probe (x); DROP TABLE fault_probe;")
                .await
                .expect("DROP TABLE is not stopped by the view");
            storage
                .conn
                .execute("CREATE TABLE fault_probe (x)", ())
                .await
                .expect("probe table");
            let rename = storage
                .conn
                .execute("ALTER TABLE fault_probe RENAME TO fault_probe2", ())
                .await
                .expect_err("RENAME is stopped by the view");
            assert!(rename.to_string().contains("rebuild_fault"), "{rename}");
            storage
                .conn
                .execute("DROP TABLE fault_probe", ())
                .await
                .expect("drop probe");
            // Schema AND rows, because "rolled back" is both: an error returned
            // over a half-copied table would satisfy neither.
            let before_schema = without_identity_index(edges_schema(&storage).await);
            let before_rows = hydrated_edges(&storage, &edge).await;

            let err = storage
                .ensure_schema()
                .await
                .expect_err("planted fault must fail the rebuild");
            assert!(
                matches!(&err, SqliteError::Backend(_))
                    && err.to_string().contains("rebuild_fault"),
                "expected the planted view to fail the rebuild, got {err:?}"
            );
            assert_eq!(
                edges_schema(&storage).await,
                before_schema,
                "legacy table, its indexes and no scratch table"
            );
            assert_eq!(
                hydrated_edges(&storage, &edge).await,
                before_rows,
                "every row exactly as it was"
            );
            assert_eq!(before_rows.len(), 1, "the comparison above is not vacuous");
            storage
                .conn
                .execute("DROP VIEW rebuild_fault", ())
                .await
                .expect("clear fault");
            edge
        };

        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        storage.ensure_schema().await.expect("next open completes");
        assert!(
            edges_table_sql(&storage)
                .await
                .contains(EDGE_SPAN_CHECK_SQL)
        );
        assert_eq!(hydrated_edges(&storage, &edge).await.len(), 1);
        assert!(insert_partial_span(&storage, &edge).await.is_err());
    }

    /// Authored corpus fixture with current axes but no node UUID.
    /// Its declared domain is not a backfill for real historical files.
    const PRE_UUID_NODES_SQL: &str = r#"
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
            version_end INTEGER NOT NULL DEFAULT 9223372036854775807,
            git_start INTEGER NOT NULL,
            git_end INTEGER NOT NULL DEFAULT 9223372036854775807,
            snapshot_start INTEGER NOT NULL,
            snapshot_end INTEGER NOT NULL DEFAULT 9223372036854775807,
            temporal_domain TEXT NOT NULL DEFAULT 'corpus' CHECK (temporal_domain IN ('corpus', 'work_edit')),
            edit_start INTEGER NOT NULL,
            edit_end INTEGER,
            enrichment_json TEXT,
            enrichment_status TEXT,
            review_due INTEGER,
            review_pass INTEGER,
            content TEXT,
            veracity REAL,
            embedding_rejected INTEGER NOT NULL DEFAULT 0,
            external_calls_json TEXT,
            split_label_json TEXT,
            structural_only INTEGER NOT NULL DEFAULT 0 CHECK (structural_only IN (0, 1)),
            PRIMARY KEY (scope_kind, artifact_id, branch, node_id, edit_start)
        );
        CREATE INDEX idx_nodes_open_by_file
            ON nodes (scope_kind, artifact_id, branch, file_path)
            WHERE snapshot_end = 9223372036854775807;
    "#;

    /// One integer a statement answers.
    async fn scalar(storage: &SqliteStorage, sql: &str) -> i64 {
        storage
            .conn
            .query(sql, ())
            .await
            .expect("query")
            .next()
            .await
            .expect("row fetch")
            .expect("one row")
            .get(0)
            .expect("integer")
    }

    /// `(rowid, node_id, uuid)` of every node row, by rowid.
    async fn node_rows(storage: &SqliteStorage) -> Vec<(i64, String, Option<String>)> {
        let has_uuid = scalar(
            storage,
            "SELECT count(*) FROM pragma_table_info('nodes') WHERE name = 'uuid'",
        )
        .await
            == 1;
        let uuid = if has_uuid { "uuid" } else { "NULL" };
        let mut rows = storage
            .conn
            .query(
                &format!("SELECT rowid, node_id, {uuid} FROM nodes ORDER BY rowid"),
                (),
            )
            .await
            .expect("node rows");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push((
                row.get(0).expect("rowid"),
                row.get(1).expect("node_id"),
                row.get(2).expect("uuid"),
            ));
        }
        out
    }

    /// The node ids the keyword index finds for `word`, through the rowid
    /// join every keyword read uses.
    async fn keyword_node_ids(storage: &SqliteStorage, word: &str) -> Vec<String> {
        let mut rows = storage
            .conn
            .query(
                "SELECT n.node_id FROM nodes_fts JOIN nodes n ON n.rowid = nodes_fts.rowid
                 WHERE nodes_fts MATCH ?1 ORDER BY n.node_id",
                [word],
            )
            .await
            .expect("keyword query");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            out.push(row.get(0).expect("node_id"));
        }
        out
    }

    /// A legacy graph: pre-uuid nodes with a live keyword index, rowids with a
    /// gap so a renumbering copy would be caught, two snapshots named, and a
    /// pre-uuid edge.
    async fn seed_legacy_graph(storage: &SqliteStorage) {
        storage
            .conn
            .execute_batch(PRE_UUID_NODES_SQL)
            .await
            .expect("legacy nodes");
        storage
            .ensure_search_schema()
            .await
            .expect("keyword index over the legacy table");
        let insert = |id: &'static str, start: i64, end: Option<i64>, body: &'static str| {
            storage.conn.execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                     version_start, version_end, git_start, git_end, snapshot_start, snapshot_end,
                     edit_start, edit_end, content)
                 VALUES ('artifact', 'github.com/me/foo', 'main', ?1, 'code.Function', ?1,
                     ?2, coalesce(?3, 9223372036854775807), ?2, coalesce(?3, 9223372036854775807),
                     ?2 / 1000000, coalesce(?3 / 1000000, 9223372036854775807), ?2, ?3, ?4)",
                (id, start, end, body),
            )
        };
        insert(
            "github.com/me/foo@main/a",
            1_000_000,
            Some(2_000_000),
            "qzvalpha",
        )
        .await
        .expect("a@1");
        insert("github.com/me/foo@main/gone", 1_000_000, None, "qzvgone")
            .await
            .expect("gone");
        insert("github.com/me/foo@main/a", 2_000_000, None, "qzvbeta")
            .await
            .expect("a@2");
        storage
            .conn
            .execute(
                "DELETE FROM nodes WHERE node_id = 'github.com/me/foo@main/gone'",
                (),
            )
            .await
            .expect("leave a rowid gap");
        storage
            .conn
            .execute_batch(PRE_SPAN_EDGES_SQL)
            .await
            .expect("legacy edges");
        storage
            .conn
            .execute(
                "INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                    relation_kind, algo_provenance, confidence, confidence_tier, version_start,
                    git_start, snapshot_start, edit_start)
                 VALUES ('artifact', 'github.com/me/foo', 'main', 'github.com/me/foo@main/a',
                    'github.com/me/foo@main/b', 'depends_on', 'calls', 'lsp@0.1.0', 0.9,
                    'EXTRACTED', 2000000, 2, 2, 2000000)",
                (),
            )
            .await
            .expect("legacy edge");
    }

    /// A never-recorded time is exactly one second before the upgrade, so it
    /// neither equals nor follows it, across a day boundary too.
    #[test]
    fn a_backfilled_time_is_one_second_before_the_upgrade() {
        for (upgraded, expected) in [
            ("2026-10-09T23:12:40.503Z", "2026-10-09T23:12:39.503Z"),
            ("2026-10-10T00:00:00.500Z", "2026-10-09T23:59:59.500Z"),
        ] {
            let backfilled = backfilled_time(upgraded).expect("in range");
            assert_eq!(backfilled, expected);
            let (b, u) = (
                hylla_sqlite::utc::parse_ms(&backfilled).expect("ms"),
                hylla_sqlite::utc::parse_ms(upgraded).expect("ms"),
            );
            assert!(
                b < u,
                "{backfilled} equals or follows the upgrade {upgraded}"
            );
        }
        assert!(
            matches!(
                backfilled_time("0000-01-01T00:00:00.999Z"),
                Err(SqliteError::Time(_))
            ),
            "a second before the earliest storable instant is refused, not wrapped"
        );
    }

    /// A legacy file gains a uuid on every node and edge row exactly once,
    /// keeps every rowid so the keyword index still finds the right rows,
    /// dates every snapshot its windows name as backfilled, and is stamped;
    /// reopening changes nothing.
    #[tokio::test]
    async fn a_legacy_graph_gains_uuids_dated_snapshots_and_a_schema_version_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        seed_legacy_graph(&storage).await;
        let before = node_rows(&storage).await;
        assert_eq!(
            before
                .iter()
                .map(|(rowid, _, _)| *rowid)
                .collect::<Vec<_>>(),
            [1, 3],
            "the fixture has a rowid gap"
        );
        assert_eq!(storage.schema_version().await.expect("version"), 0);

        let upgrade_began =
            hylla_sqlite::utc::parse_ms(&hylla_sqlite::utc::now().expect("now")).expect("ms");
        storage.ensure_schema().await.expect("upgrade");
        assert_high_water_indexes(&storage).await;
        let upgrade_ended =
            hylla_sqlite::utc::parse_ms(&hylla_sqlite::utc::now().expect("now")).expect("ms");

        // The upgrade ran somewhere in [began, ended]; a backfilled time is one
        // second before it, so one that equals or follows it lands outside.
        let mut rows = storage
            .conn
            .query(
                "SELECT created_at FROM snapshots WHERE backfilled = 1 ORDER BY snapshot",
                (),
            )
            .await
            .expect("backfilled times");
        let mut backfilled: Vec<String> = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            backfilled.push(row.get(0).expect("created_at"));
        }
        assert_eq!(backfilled.len(), 2);
        for created_at in &backfilled {
            let ms = hylla_sqlite::utc::parse_ms(created_at).expect("stored form");
            assert!(
                (upgrade_began..=upgrade_ended).contains(&(ms + 1_000)),
                "backfilled {created_at} is not one second before an upgrade in \
                 [{upgrade_began}, {upgrade_ended}] ms"
            );
        }

        let after = node_rows(&storage).await;
        assert_eq!(after.len(), 2);
        for ((rowid, id, _), (new_rowid, new_id, uuid)) in before.iter().zip(&after) {
            assert_eq!((rowid, id), (new_rowid, new_id), "rowid carried over");
            assert_eq!(uuid.as_deref().map(str::len), Some(36), "{id} has a uuid");
        }
        assert_ne!(after[0].2, after[1].2, "each version row its own uuid");
        assert_eq!(
            keyword_node_ids(&storage, "qzvbeta").await,
            ["github.com/me/foo@main/a"]
        );
        assert!(keyword_node_ids(&storage, "qzvgone").await.is_empty());
        assert_eq!(
            scalar(
                &storage,
                "SELECT count(*) FROM edges WHERE length(uuid) = 36"
            )
            .await,
            1
        );
        assert_eq!(
            scalar(
                &storage,
                "SELECT count(*) FROM snapshots WHERE backfilled = 1
                 AND snapshot IN (1000000, 2000000) AND length(created_at) = 24"
            )
            .await,
            2,
            "both named snapshots dated, marked backfilled"
        );
        assert_eq!(scalar(&storage, "SELECT count(*) FROM snapshots").await, 2);
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );

        let snapshots_before = scalar(&storage, "SELECT count(*) FROM snapshots").await;
        drop(storage);
        let reopened = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        reopened.ensure_schema().await.expect("reopen is a no-op");
        assert_eq!(node_rows(&reopened).await, after, "uuids minted once");
        assert_eq!(
            scalar(&reopened, "SELECT count(*) FROM snapshots").await,
            snapshots_before
        );
    }

    /// A fault after the legacy `nodes` table is dropped rolls the whole
    /// rebuild back, unstamped, and the next open completes it.
    #[tokio::test]
    async fn the_nodes_uuid_rebuild_survives_a_fault_mid_rebuild() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        {
            let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
                .await
                .expect("open");
            seed_legacy_graph(&storage).await;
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
            let before = node_rows(&storage).await;
            let err = storage
                .ensure_schema()
                .await
                .expect_err("planted fault must fail the rebuild");
            assert!(err.to_string().contains("rebuild_fault"), "{err:?}");
            assert_eq!(node_rows(&storage).await, before, "rows untouched");
            assert_eq!(
                scalar(
                    &storage,
                    "SELECT count(*) FROM sqlite_master WHERE name = 'nodes_uuid_rebuild'"
                )
                .await,
                0,
                "no scratch table left"
            );
            assert_eq!(storage.schema_version().await.expect("version"), 0);
            storage
                .conn
                .execute("DROP VIEW rebuild_fault", ())
                .await
                .expect("clear fault");
        }
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        storage.ensure_schema().await.expect("next open completes");
        assert!(
            node_rows(&storage)
                .await
                .iter()
                .all(|(_, _, u)| u.is_some())
        );
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );
    }

    /// A file stamped by a newer build is refused before any DDL runs: no
    /// table is created and the stamp is left as found.
    #[tokio::test]
    async fn a_file_from_a_newer_build_is_refused_untouched() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let newer = CORPUS_SCHEMA_VERSION + 1;
        rusqlite::Connection::open(&path)
            .expect("plain open")
            .execute_batch(&format!("PRAGMA user_version = {newer}"))
            .expect("stamp newer");

        let before_bytes = std::fs::read(&path).expect("bytes before open");
        let err = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .err()
            .expect("a newer file is refused at open");
        assert!(
            matches!(err, SqliteError::SchemaTooNew { found, supported }
                if found == newer && supported == CORPUS_SCHEMA_VERSION),
            "{err:?}"
        );
        let conn = rusqlite::Connection::open(&path).expect("inspect refused file");
        assert_eq!(
            conn.query_row("SELECT count(*) FROM sqlite_master", (), |row| row
                .get::<_, i64>(0))
                .expect("schema count"),
            0,
            "nothing created"
        );
        assert_eq!(
            conn.query_row("PRAGMA user_version", (), |row| row.get::<_, i64>(0))
                .expect("stamp"),
            newer,
            "stamp left as found"
        );
        assert_eq!(std::fs::read(&path).expect("refused bytes"), before_bytes);
    }

    #[test]
    fn temporal_shape_requires_each_axis_and_the_edit_key_on_both_tables() {
        for (table, ddl) in [("nodes", nodes_columns!()), ("edges", edges_columns!())] {
            let conn = rusqlite::Connection::open_in_memory().expect("control connection");
            conn.execute_batch(&format!("CREATE TABLE {table} {ddl}"))
                .expect("current shape");
            require_temporal_shape(&conn).expect("current graph shape accepted");
            for endpoint in [
                "version_start",
                "version_end",
                "git_start",
                "git_end",
                "snapshot_start",
                "snapshot_end",
                "edit_start",
            ] {
                let conn = rusqlite::Connection::open_in_memory().expect("probe connection");
                let wrong = ddl.replace(
                    &format!("{endpoint} INTEGER NOT NULL"),
                    &format!("{endpoint} INTEGER"),
                );
                assert_ne!(wrong, ddl, "probe changes {table}.{endpoint}");
                conn.execute_batch(&format!("CREATE TABLE {table} {wrong}"))
                    .expect("nullable endpoint fixture");
                assert!(
                    matches!(require_temporal_shape(&conn), Err(SqliteError::IncompatibleTemporalSchema { table: found, .. }) if found == table)
                );
            }
            let conn = rusqlite::Connection::open_in_memory().expect("key probe connection");
            let wrong_key = ddl.replace(", edit_start)", ", snapshot_start)");
            assert_ne!(wrong_key, ddl);
            conn.execute_batch(&format!("CREATE TABLE {table} {wrong_key}"))
                .expect("wrong key fixture");
            assert!(matches!(
                require_temporal_shape(&conn),
                Err(SqliteError::IncompatibleTemporalSchema { .. })
            ));
        }
    }

    #[test]
    fn axis_tables_without_declared_domain_are_refused_without_backfill() {
        for (table, ddl) in [("nodes", nodes_columns!()), ("edges", edges_columns!())] {
            let conn = rusqlite::Connection::open_in_memory().unwrap();
            let old = ddl.replace("    temporal_domain TEXT NOT NULL CHECK (temporal_domain IN ('corpus', 'work_edit')),\n", "");
            assert_ne!(old, ddl);
            conn.execute_batch(&format!("CREATE TABLE {table} {old}"))
                .unwrap();
            let before: String = conn
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert!(
                matches!(require_temporal_shape(&conn), Err(SqliteError::IncompatibleTemporalSchema { table: found, .. }) if found == table)
            );
            let after: String = conn
                .query_row(
                    "SELECT sql FROM sqlite_master WHERE type='table' AND name=?1",
                    [table],
                    |row| row.get(0),
                )
                .unwrap();
            assert_eq!(before, after);
        }
    }

    #[tokio::test]
    async fn a_pre_axis_version_2_file_is_refused_before_any_schema_mutation() {
        for table in ["nodes", "edges"] {
            let dir = tempfile::tempdir().expect("tempdir");
            let path = dir.path().join("hylla.db");
            let conn = rusqlite::Connection::open(&path).expect("plain open");
            conn.execute_batch(&format!(
                "CREATE TABLE {table} (identity TEXT PRIMARY KEY, version_start INTEGER NOT NULL, version_end INTEGER);
                 INSERT INTO {table} VALUES ('keep-me', 1000000, NULL);
                 CREATE INDEX legacy_window ON {table}(version_start);
                 PRAGMA user_version = 2;"
            )).expect("pre-axis version 2 fixture");
            let before_schema = dependents(&conn, table);
            let before_rows = rows_without_uuid(&conn, table);
            drop(conn);
            let before_bytes = std::fs::read(&path).expect("bytes before open");
            let err = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
                .await
                .err()
                .expect("pre-axis file refused at open");
            assert!(
                matches!(&err, SqliteError::IncompatibleTemporalSchema { table: found, .. } if found == table),
                "{err:?}"
            );
            let message = err.to_string();
            assert!(message.contains("compatible Hylla"), "{message}");
            assert!(message.contains("new empty database"), "{message}");
            assert!(
                message.contains("automatic conversion is not supported"),
                "{message}"
            );
            let conn = rusqlite::Connection::open(&path).expect("inspect refused file");
            assert_eq!(
                conn.query_row("PRAGMA user_version", (), |row| row.get::<_, i64>(0))
                    .expect("stamp"),
                2
            );
            assert_eq!(
                conn.query_row(
                    "SELECT count(*) FROM sqlite_master WHERE type = 'table'",
                    (),
                    |row| row.get::<_, i64>(0)
                )
                .expect("table count"),
                1
            );
            assert_eq!(dependents(&conn, table), before_schema);
            assert_eq!(rows_without_uuid(&conn, table), before_rows);
            assert_eq!(std::fs::read(&path).expect("refused bytes"), before_bytes);
        }
    }

    /// A fresh file is stamped at the current version on its first open.
    #[tokio::test]
    async fn a_fresh_file_is_stamped_at_the_current_version() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );
    }

    /// `ddl` without its `uuid` column: the table's shape before version 2.
    fn without_uuid(ddl: &str) -> String {
        let clause = concat!(
            "uuid TEXT NOT NULL UNIQUE ",
            hylla_sqlite::uuid_v4_default!()
        );
        let at = ddl.find(clause).expect("a uuid column");
        let (head, tail) = (&ddl[..at], &ddl[at + clause.len()..]);
        match tail.strip_prefix(',') {
            Some(tail) => format!("{head}{tail}"),
            None => {
                let comma = head.rfind(',').expect("a column before uuid");
                format!("{}{}{tail}", &head[..comma], &head[comma + 1..])
            }
        }
    }

    /// Rows in every table version 2 gives a uuid, with rowid gaps, and the
    /// two indexes those tables carry.
    const VERSION_1_ROWS_SQL: &str = "
        INSERT INTO artifacts (rowid, artifact_id, branch, display_name, latest_version)
            VALUES (3, 'github.com/me/foo', 'main', 'foo', 2000000);
        INSERT INTO artifact_mutation_epochs (artifact_id, branch, epoch)
            VALUES ('github.com/me/foo', 'main', 3);
        INSERT INTO snapshot_versions (rowid, artifact_id, branch, snapshot, label, git_hash)
            VALUES (2, 'github.com/me/foo', 'main', 1000000, 'v1', 'abc123'),
                   (7, 'github.com/me/foo', 'main', 2000000, NULL, NULL);
        INSERT INTO doi_nodes (doi, scope_kind, artifact_id, branch, node_id)
            VALUES ('10.1/x', 'artifact', 'github.com/me/foo', 'main', 'github.com/me/foo@main/a');
        INSERT INTO activation (node_id, usage_count, last_used_snapshot)
            VALUES ('github.com/me/foo@main/a', 2, 1000000);
        CREATE INDEX idx_doi_nodes_doi ON doi_nodes (doi);
        CREATE UNIQUE INDEX idx_snapshot_versions_git_hash
            ON snapshot_versions (artifact_id, branch, git_hash)
            WHERE git_hash IS NOT NULL;
    ";

    /// A file as version 1 left it: the six tables without their uuid, a row
    /// or more in each, stamped 1.
    fn seed_version_1_file(path: &std::path::Path) {
        let conn = rusqlite::Connection::open(path).expect("plain open");
        for (table, _, columns_ddl) in UUID_TABLES {
            conn.execute_batch(&format!(
                "CREATE TABLE {table} {}",
                without_uuid(columns_ddl)
            ))
            .unwrap_or_else(|error| panic!("{table}: {error}"));
        }
        conn.execute_batch(VERSION_1_ROWS_SQL)
            .expect("version 1 rows");
        conn.execute_batch(&naming_checkpoint_columns(
            "INSERT INTO ingest_checkpoints VALUES (
                'github.com/me/foo', 'main', 2000000, 1000000,
                0, NULL, NULL, NULL, NULL, NULL,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'applied', 1, x'01', 0, 0, 0, 0, 0, 0, NULL
            )",
        ))
        .expect("version 1 checkpoint");
        conn.execute_batch("PRAGMA user_version = 1")
            .expect("stamp 1");
    }

    /// Every row of `table`, by rowid, each value quoted, the uuid left out.
    fn rows_without_uuid(conn: &rusqlite::Connection, table: &str) -> Vec<String> {
        let columns: Vec<String> = table_columns(conn, table)
            .expect("columns")
            .into_iter()
            .filter(|column| column != "uuid")
            .map(|column| format!("quote({column})"))
            .collect();
        let mut stmt = conn
            .prepare(&format!(
                "SELECT rowid || ':' || {} FROM {table} ORDER BY rowid",
                columns.join(" || ',' || ")
            ))
            .expect("prepare");
        stmt.query_map((), |row| row.get(0))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("row")
    }

    /// The indexes and triggers `table` declares, by name.
    fn dependents(conn: &rusqlite::Connection, table: &str) -> Vec<(String, String)> {
        let mut stmt = conn
            .prepare(
                "SELECT name, sql FROM sqlite_master
                 WHERE tbl_name = ?1 AND type IN ('index', 'trigger') AND sql IS NOT NULL
                 ORDER BY name",
            )
            .expect("prepare");
        stmt.query_map([table], |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("row")
    }

    /// Ranges over every table on disk, not over a list of the ones expected:
    /// each has a `uuid` column, every row a distinct v4-shaped one. Returns
    /// `(tables, rows)` read, so a caller can refuse a vacuous pass. The
    /// keyword index's own tables are the exemption: they index `nodes` rows
    /// rather than hold rows of their own.
    fn every_row_has_its_own_uuid(conn: &rusqlite::Connection) -> (usize, i64) {
        let tables: Vec<String> = conn
            .prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table'
                   AND name NOT LIKE 'sqlite\\_%' ESCAPE '\\'
                   AND name NOT LIKE 'nodes\\_fts%' ESCAPE '\\'
                 ORDER BY name",
            )
            .expect("prepare")
            .query_map((), |row| row.get(0))
            .expect("tables")
            .collect::<Result<_, _>>()
            .expect("table");
        let mut rows = 0;
        for table in &tables {
            assert!(
                has_column(conn, table, "uuid").expect("columns"),
                "{table} has no uuid column"
            );
            let (all, distinct, shaped): (i64, i64, i64) = conn
                .query_row(
                    &format!(
                        "SELECT count(*), count(DISTINCT uuid),
                                count(*) FILTER (WHERE length(uuid) = 36
                                    AND substr(uuid, 15, 1) = '4'
                                    AND uuid NOT GLOB '*[^0-9a-f-]*')
                         FROM {table}"
                    ),
                    (),
                    |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
                )
                .expect("uuid counts");
            assert_eq!((distinct, shaped), (all, all), "{table}");
            rows += all;
        }
        (tables.len(), rows)
    }

    /// A version 1 file gains a uuid on every row of every table in one step:
    /// each row and rowid kept, each index kept, stamped 2, and a second open
    /// mints nothing new.
    #[tokio::test]
    async fn a_version_1_file_gains_a_uuid_on_every_row_once() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        seed_version_1_file(&path);
        let (before_rows, before_dependents): (Vec<_>, Vec<_>) = {
            let conn = rusqlite::Connection::open(&path).expect("plain open");
            UUID_TABLES
                .iter()
                .map(|(table, ..)| (rows_without_uuid(&conn, table), dependents(&conn, table)))
                .unzip()
        };
        assert!(
            before_rows.iter().all(|rows| !rows.is_empty()),
            "every table seeded"
        );

        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(std::num::NonZeroU32::new(8).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("upgrade");
        assert_eq!(storage.schema_version().await.expect("version"), 2);
        drop(storage);

        let conn = rusqlite::Connection::open(&path).expect("plain open");
        let (tables, rows) = every_row_has_its_own_uuid(&conn);
        assert!(
            tables >= 10 && rows >= 7,
            "read {tables} tables, {rows} rows"
        );
        for (index, (table, ..)) in UUID_TABLES.iter().enumerate() {
            assert_eq!(
                rows_without_uuid(&conn, table),
                before_rows[index],
                "{table}"
            );
            assert_eq!(
                dependents(&conn, table),
                before_dependents[index],
                "{table}"
            );
        }
        let uuids = |conn: &rusqlite::Connection| -> Vec<String> {
            UUID_TABLES
                .iter()
                .flat_map(|(table, ..)| {
                    conn.prepare(&format!("SELECT uuid FROM {table} ORDER BY rowid"))
                        .expect("prepare")
                        .query_map((), |row| row.get::<_, String>(0))
                        .expect("rows")
                        .collect::<Result<Vec<_>, _>>()
                        .expect("uuid")
                })
                .collect()
        };
        let minted = uuids(&conn);
        drop(conn);

        let reopened = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        reopened.ensure_schema().await.expect("reopen is a no-op");
        drop(reopened);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        assert_eq!(uuids(&conn), minted, "uuids minted once");
    }

    /// The step is one transaction: a refusal at its LAST table leaves every
    /// earlier table without its uuid and the file at version 1, and the next
    /// open completes the whole step.
    #[tokio::test]
    async fn the_version_2_step_is_all_or_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        seed_version_1_file(&path);
        let (last, ..) = UUID_TABLES[UUID_TABLES.len() - 1];
        rusqlite::Connection::open(&path)
            .expect("plain open")
            .execute_batch(&format!("ALTER TABLE {last} ADD COLUMN stray_note TEXT"))
            .expect("a column the full shape has no place for");

        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        let error = storage
            .ensure_schema()
            .await
            .expect_err("the stray column refuses the step");
        assert!(
            matches!(&error, SqliteError::CorruptRow(detail) if detail.contains("stray_note")),
            "{error:?}"
        );
        assert_eq!(storage.schema_version().await.expect("version"), 1);
        drop(storage);
        {
            let conn = rusqlite::Connection::open(&path).expect("plain open");
            for (table, scratch, _) in UUID_TABLES {
                assert!(
                    !has_column(&conn, table, "uuid").expect("columns"),
                    "{table}"
                );
                let leaked: i64 = conn
                    .query_row(
                        "SELECT count(*) FROM sqlite_master WHERE name = ?1",
                        [scratch],
                        |row| row.get(0),
                    )
                    .expect("scratch");
                assert_eq!(leaked, 0, "{scratch}");
            }
            conn.execute_batch(&format!("ALTER TABLE {last} DROP COLUMN stray_note"))
                .expect("clear the stray column");
        }

        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("reopen");
        storage.ensure_schema().await.expect("next open completes");
        assert_eq!(storage.schema_version().await.expect("version"), 2);
        drop(storage);
        let (tables, rows) =
            every_row_has_its_own_uuid(&rusqlite::Connection::open(&path).expect("plain open"));
        assert!(
            tables >= 10 && rows >= 7,
            "read {tables} tables, {rows} rows"
        );
    }

    /// A stored row the declared shape refuses (here a checkpoint in a state
    /// no writer makes, stored past its CHECK) refuses the whole step loudly:
    /// nothing rebuilt, the file left at version 1, never a row dropped.
    #[tokio::test]
    async fn a_row_the_declared_shape_refuses_stops_the_version_2_step() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        seed_version_1_file(&path);
        rusqlite::Connection::open(&path)
            .expect("plain open")
            .execute_batch(
                "PRAGMA ignore_check_constraints = ON;
                 UPDATE ingest_checkpoints SET state = 'reserved';",
            )
            .expect("a row past its CHECK");

        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        let error = storage
            .ensure_schema()
            .await
            .expect_err("the refused row stops the step");
        assert!(
            error.to_string().contains("CHECK constraint failed"),
            "{error:?}"
        );
        assert_eq!(storage.schema_version().await.expect("version"), 1);
        drop(storage);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        for (table, ..) in UUID_TABLES {
            assert!(
                !has_column(&conn, table, "uuid").expect("columns"),
                "{table}"
            );
        }
        assert_eq!(
            rows_without_uuid(&conn, "ingest_checkpoints").len(),
            1,
            "the refused row is still there"
        );
    }

    /// A fresh store, written through each table's own write path, holds a
    /// uuid on every row of every table.
    #[tokio::test]
    async fn a_fresh_store_gives_every_row_a_uuid() {
        use hylla_model::{ArtifactRef, Scope, Snapshot};
        use hylla_storage::{ArtifactMeta, ExternalFact, SnapshotVersion};
        use hylla_test_support::fixtures::{make_changeset, make_node};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        let artifact = ArtifactRef::new("github.com/me/fresh", "main").expect("ref");
        let c1 = Snapshot::committed(1).expect("c1").value();
        let node = make_node(&artifact, "a", c1);
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fresh".into(),
                    latest_version: Snapshot::new(c1),
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("artifact");
        storage
            .apply(make_changeset(
                Scope::Artifact(artifact.clone()),
                vec![node.clone()],
            ))
            .await
            .expect("apply");
        storage
            .record_snapshot_version(
                &artifact,
                &SnapshotVersion {
                    snapshot: Snapshot::new(c1),
                    version: None,
                    label: Some("v1".into()),
                    git_hash: None,
                },
            )
            .await
            .expect("mapping");
        storage
            .record_doi_binding("10.1/x", &Scope::Artifact(artifact.clone()), &node.core.id)
            .await
            .expect("doi");
        storage
            .record_external_facts(&[ExternalFact {
                doi: "10.1/x".into(),
                fact_kind: "retraction".into(),
                source: "test".into(),
                payload_json: "{}".into(),
                retrieved_at: 1_760_051_560_503,
            }])
            .await
            .expect("fact");
        storage
            .record_activation(std::slice::from_ref(&node.core.id), Snapshot::new(c1))
            .await
            .expect("activation");
        drop(storage);

        let conn = rusqlite::Connection::open(&path).expect("plain open");
        let (tables, rows) = every_row_has_its_own_uuid(&conn);
        assert!(
            tables >= 10 && rows >= 8,
            "read {tables} tables, {rows} rows"
        );
    }
}
