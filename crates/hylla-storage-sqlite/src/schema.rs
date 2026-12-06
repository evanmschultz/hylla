//! Schema DDL for the embedded SQLite adapter.
//!
//! Four tables carry the write side: `artifacts` (bookkeeping, keyed by the
//! identity-triple foundation key), `nodes`, `edges`, and `snapshot_versions`
//! (the write-once snapshot↔release-identity mapping, F4 ruling — keyed by
//! `(artifact_id, branch, snapshot)`, nullable
//! `version`/`scheme`/`label`/`git_hash` (`scheme` = the release-encoding
//! discriminator, NULL-paired with `version`); served by [`crate::mapping`]).
//! Both graph
//! tables are keyed by `(scope_kind, artifact_id,
//! branch, <identity columns>, snapshot_start)` — the composite primary key
//! that lets [`crate::apply`]'s window-closing upsert coexist with a real
//! history row: closing a window only ever touches `snapshot_end` on the
//! prior row, it never deletes it, so a second `apply()` for the same
//! identity leaves BOTH rows physically present (real time-travel).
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
//! Two further tables carry the veracity side-store (its poisoning defense:
//! DOI-keyed external facts only; served by
//! [`crate::external_facts`]): `external_facts` (append-only DOI-keyed evidence
//! `veracity` is derived FROM) and `doi_nodes` (the DOI↔node binding). Both are
//! DELIBERATELY outside the graph write path — never touched by
//! [`crate::apply`]/`ChangeSet` (the ONLY `nodes`/`edges` write unit), exactly
//! like the non-versioned activation side-table — so a fact fetch or a `--doi`
//! bind never mints a graph snapshot.
//!
//! A third such side-table, `activation` (the third weight axis, served
//! by [`crate::activation`]), holds the NON-VERSIONED usage signal
//! (`usage_count`, `last_used_snapshot`) UPSERTed in place — likewise never
//! through `apply()`, so a reinforce mints no snapshot and leaves temporal
//! reads byte-identical.

use std::collections::BTreeSet;

use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use hylla_sqlite::upgrade::{Probe, UpgradeLeave};
use hylla_storage::{BoardFormat, WORK_FORMAT_COMPACT, WORK_FORMAT_LEAN};

use crate::window::{Layout, PerLayout, in_layout, per_layout};
use crate::{SqliteError, SqliteStorage, StoreRole};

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

/// One look of [`SqliteStorage::schema_looks`]: `true` when its step would
/// write nothing on this file.
pub(crate) type SchemaLook<'a> = Box<dyn Fn(&Connection) -> Result<bool, SqliteError> + 'a>;

fn look<'a>(current: impl Fn(&Connection) -> Result<bool, SqliteError> + 'a) -> SchemaLook<'a> {
    Box::new(current)
}

/// Whether `table` has every column of `wanted`.
fn columns_present<'a>(
    conn: &Connection,
    table: &str,
    wanted: impl IntoIterator<Item = &'a str>,
) -> Result<bool, SqliteError> {
    let present = table_columns(conn, table)?;
    Ok(wanted
        .into_iter()
        .all(|column| present.iter().any(|name| name == column)))
}

/// Whether running `sql` would write nothing: every object it makes with
/// `IF NOT EXISTS` is present by name, and every object it drops with
/// `IF EXISTS` is absent. Such a statement never rewrites an object it
/// finds, so the name decides.
///
/// # Errors
/// [`SqliteError::Backend`] if the read fails.
pub(crate) fn objects_current(conn: &Connection, sql: &str) -> Result<bool, SqliteError> {
    let (made, dropped) = guarded_object_names(sql);
    for name in made {
        if !object_present(conn, name)? {
            return Ok(false);
        }
    }
    for name in dropped {
        if object_present(conn, name)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// SQLite matches an object's name whatever its case, so the look does too.
fn object_present(conn: &Connection, name: &str) -> Result<bool, SqliteError> {
    Ok(conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = ?1 COLLATE NOCASE)",
        [name],
        |row| row.get(0),
    )?)
}

/// The names `sql` makes with `IF NOT EXISTS` and the names it drops with
/// `IF EXISTS`, read from its words. Comments and string literals are left
/// out, and a schema qualifier such as `main.` is read past to the name.
pub(crate) fn guarded_object_names(sql: &str) -> (Vec<&str>, Vec<&str>) {
    let words = sql_words(sql);
    let is = |at: usize, word: &str| {
        words
            .get(at)
            .is_some_and(|found| found.eq_ignore_ascii_case(word))
    };
    let name = |at: usize| {
        if is(at + 1, ".") {
            words.get(at + 2).copied()
        } else {
            words.get(at).copied()
        }
    };
    let mut made = Vec::new();
    let mut dropped = Vec::new();
    for at in 0..words.len() {
        if is(at, "IF") && is(at + 1, "NOT") && is(at + 2, "EXISTS") {
            made.extend(name(at + 3));
        } else if is(at, "DROP") && is(at + 2, "IF") && is(at + 3, "EXISTS") {
            dropped.extend(name(at + 4));
        }
    }
    (made, dropped)
}

/// The words of `sql`, each `.` between them as a word of its own, with
/// `--` and `/* */` comments and `'...'` string literals left out.
fn sql_words(sql: &str) -> Vec<&str> {
    let bytes = sql.as_bytes();
    let is_word = |byte: &u8| byte.is_ascii_alphanumeric() || *byte == b'_';
    let mut words = Vec::new();
    let mut at = 0;
    while let Some(rest) = bytes.get(at..).filter(|rest| !rest.is_empty()) {
        let skip = if rest.starts_with(b"--") {
            rest.iter()
                .position(|byte| *byte == b'\n')
                .unwrap_or(rest.len())
        } else if rest.starts_with(b"/*") {
            rest.windows(2)
                .skip(2)
                .position(|pair| pair == b"*/")
                .map_or(rest.len(), |end| end + 4)
        } else if rest.starts_with(b"'") {
            rest.iter()
                .skip(1)
                .position(|byte| *byte == b'\'')
                .map_or(rest.len(), |end| end + 2)
        } else if rest.starts_with(b".") {
            words.push(".");
            1
        } else if rest.first().is_some_and(is_word) {
            let length = rest
                .iter()
                .position(|byte| !is_word(byte))
                .unwrap_or(rest.len());
            // A word is ASCII and so ends on a character boundary.
            words.extend(sql.get(at..at + length));
            length
        } else {
            1
        };
        at += skip;
    }
    words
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
    snapshot_start INTEGER NOT NULL,
    snapshot_end INTEGER,
    span_ordinal INTEGER,
    span_start INTEGER,
    span_end INTEGER,
    uuid TEXT NOT NULL UNIQUE "#,
            hylla_sqlite::uuid_v4_default!(),
            r#",
    CHECK ("#,
            edge_span_rule!(),
            r#"),
    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, snapshot_start)
)"#
        )
    };
}

/// The `nodes` column list and key, shared by the fresh CREATE and the legacy
/// rebuild so the two can never describe different tables.
///
/// `uuid` names one version row: a new window is a new row and so a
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
    snapshot_start INTEGER NOT NULL,
    snapshot_end INTEGER,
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
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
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
            AND publication_mapping_scheme IN ('semver_decimal', 'git_ordinal')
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
/// 2: every row of every other table carries a uuid too; the
/// keyword index, an index over `nodes` rather than rows of its own, is the
/// one table without.
/// 3: a semver release number is stored as the decimal number
/// ([`hylla_model::VersionScheme::SemverDecimal`]); a stored number the
/// decimal form cannot hold keeps its bit-packed form, and reading it refuses.
/// 4: the snapshot window columns are named `snapshot_start` and
/// `snapshot_end` ([`ensure_snapshot_column_names`]).
/// A file stamped higher was written by a newer build and is refused at open,
/// because this build would read it through column assumptions it predates.
pub const CORPUS_SCHEMA_VERSION: i64 = 4;

// A Compact board file must read as newer than every corpus version, so each
// build that predates Compact refuses it before writing.
const _: () = assert!(WORK_FORMAT_COMPACT > CORPUS_SCHEMA_VERSION);
// A Lean board file must read as newer than Compact, so a build that knows
// only Compact refuses it before writing.
const _: () = assert!(WORK_FORMAT_LEAN > WORK_FORMAT_COMPACT);

/// [`SqliteStorage::board_format`] before any schema open read the stamp.
pub(crate) const FORMAT_UNREAD: u8 = 0;
const FORMAT_LEGACY: u8 = 1;
const FORMAT_COMPACT: u8 = 2;
const FORMAT_LEAN: u8 = 3;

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
pub(crate) fn snapshot_trigger_sql(layout: Layout, table: &str) -> String {
    use crate::window::{END, START};
    // Each end names a snapshot only when it holds one: the start always, the
    // end once the window is closed.
    let start_named = format!("NEW.{START} IS NOT NULL");
    let start = (START, start_named.as_str());
    let end = (END, in_layout!(layout, |w| w::closed!("NEW.")));
    let undated = |(column, named): (&str, &str)| {
        format!(
            "({named} AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.{column}))"
        )
    };
    let record = |bound: (&str, &str)| {
        format!(
            "INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.{column}, {now}
                 WHERE {undated};",
            column = bound.0,
            now = hylla_sqlite::utc::SQL_NOW,
            undated = undated(bound),
        )
    };
    let when = format!("{} OR {}", undated(start), undated(end));
    let body = format!("{}\n{}", record(start), record(end));
    format!(
        "CREATE TRIGGER IF NOT EXISTS {table}_snapshot_ai AFTER INSERT ON {table}
    WHEN {when} BEGIN
{body}
END;
CREATE TRIGGER IF NOT EXISTS {table}_snapshot_au
    AFTER UPDATE OF snapshot_start, snapshot_end ON {table}
    WHEN {when} BEGIN
{body}
END;"
    )
}

/// The span clause as stored in `sqlite_master`; its absence marks an `edges`
/// table created before the rule existed.
const EDGE_SPAN_CHECK_SQL: &str = concat!("CHECK (", edge_span_rule!(), ")");

/// Scratch name for the checked `edges` table while it is filled.
const EDGE_REBUILD_TABLE: &str = "edges_span_rebuild";

/// The full schema DDL, run as one `execute_batch` call inside the one
/// operation that owns the store's connection, so no reader of this store sees
/// it half created.
pub(crate) const SCHEMA_SQL: PerLayout = per_layout!(|w| concat!(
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
    WHERE "#,
    w::open!(),
    r#";

CREATE TABLE IF NOT EXISTS edges "#,
    edges_columns!(),
    r#";

-- As for nodes: the primary key's index leads with the edge identity.
DROP INDEX IF EXISTS idx_edges_identity;

CREATE TABLE IF NOT EXISTS snapshot_versions "#,
    snapshot_versions_columns!(),
    r#";

-- INJECTIVE hash->ordinal INVARIANT (structural backstop): a git commit hash maps to AT MOST ONE committed snapshot per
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
-- dates itself through the snapshot at either end of its window.
-- `backfilled` marks a snapshot older than this table, whose time is only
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

CREATE TABLE IF NOT EXISTS summary_replacements_due (
    scope_kind TEXT NOT NULL CHECK (scope_kind = 'artifact'),
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    snapshot_start INTEGER NOT NULL,
    generation_uuid TEXT NOT NULL,
    invalidated_at INTEGER NOT NULL CHECK (invalidated_at > snapshot_start),
    uuid TEXT NOT NULL UNIQUE "#,
    hylla_sqlite::uuid_v4_default!(),
    r#",
    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start, invalidated_at)
);
"#
));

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
/// ready feed filters on it, and a field Hylla filters on is an indexed column.
const ENRICHMENT_INDEX_SQL: &str = r#"
CREATE INDEX IF NOT EXISTS idx_nodes_enrichment_status
    ON nodes (scope_kind, artifact_id, branch, enrichment_status);
CREATE INDEX IF NOT EXISTS idx_nodes_review_due
    ON nodes (scope_kind, artifact_id, branch, review_due);
"#;

/// The expression matches the high-water aggregates so retained history needs
/// one endpoint seek per table, not a scan of every window in the scope.
pub(crate) const HIGH_WATER_INDEX_SQL: PerLayout = per_layout!(|w| concat!(
    r#"
CREATE INDEX IF NOT EXISTS idx_nodes_high_water
    ON nodes (scope_kind, artifact_id, branch, COALESCE(snapshot_end, snapshot_start));
CREATE INDEX IF NOT EXISTS idx_edges_high_water
    ON edges (scope_kind, artifact_id, branch, COALESCE(snapshot_end, snapshot_start));
CREATE INDEX IF NOT EXISTS idx_nodes_opened
    ON nodes (scope_kind, artifact_id, branch, snapshot_start);
CREATE INDEX IF NOT EXISTS idx_edges_opened
    ON edges (scope_kind, artifact_id, branch, snapshot_start);
CREATE INDEX IF NOT EXISTS idx_edges_into
    ON edges (scope_kind, artifact_id, branch, to_id, snapshot_start);
CREATE INDEX IF NOT EXISTS idx_nodes_closed
    ON nodes (scope_kind, artifact_id, branch, snapshot_end) WHERE "#,
    w::closed!(),
    r#";
CREATE INDEX IF NOT EXISTS idx_edges_closed
    ON edges (scope_kind, artifact_id, branch, snapshot_end) WHERE "#,
    w::closed!(),
    r#";
"#
));

/// The name of [`OPEN_EDGE_INTO_INDEX_SQL`].
const OPEN_EDGE_INTO_INDEX: &str = "idx_edges_open_by_to";

/// One entry per open edge, keyed by its target alone. Eviction's close of a
/// retired node's edges seeks the edges into it here; the edges out of it ride
/// the primary key. A HEAD read of the edges into one node names this index
/// and sorts that node's open edges itself. The rest of the identity stays out
/// of the key: every board write opens an edge and would pay for those bytes
/// in this entry. The text is what `sqlite_master` stores, so a current file
/// compares equal and any other definition under the same name is written
/// again ([`ensure_open_edge_into_index`]).
pub(crate) const OPEN_EDGE_INTO_INDEX_SQL: PerLayout = per_layout!(|w| concat!(
    "CREATE INDEX idx_edges_open_by_to\n    ON edges (scope_kind, artifact_id, branch, to_id)\n    WHERE ",
    w::open!()
));

/// One entry per open node window, so a read of an identity's open row seeks
/// that row alone. The primary key's index holds every version of the
/// identity and not `snapshot_end`, so the same read through it walks the whole
/// history; a board column that has taken thousands of cards holds thousands.
/// A read is allowed this index only when its own WHERE holds the term
/// `snapshot_end IS NULL` as written here.
pub(crate) const OPEN_NODE_INDEX_SQL: PerLayout = per_layout!(|w| concat!(
    r#"
CREATE INDEX IF NOT EXISTS idx_nodes_open
    ON nodes (scope_kind, artifact_id, branch, node_id) WHERE "#,
    w::open!(),
    r#";
"#
));

impl SqliteStorage {
    /// Brings the file to this build's schema: the core tables, the keyword
    /// index and, at a configured width, the vector index. This is the one
    /// schema door: [`hylla_storage::Storage::ensure_schema`] calls it, so a
    /// call by dot syntax and one through the trait do the same.
    ///
    /// A change of the stored format goes through
    /// [`hylla_sqlite::upgrade::guarded`]. The open first reads, in one read
    /// transaction, whether any step is due ([`Self::schema_probe`]). A file
    /// already in this build's shape is opened by reads alone and takes no
    /// write lock. Only a due file runs the steps, and each step looks again
    /// before it writes.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooNew`] for a file a newer build wrote, or a
    /// Compact or Lean file outside the board role, before anything is
    /// written; a
    /// vector width the file cannot serve; [`SqliteError::Backend`] if a
    /// statement fails.
    pub async fn ensure_schema(&self) -> Result<(), SqliteError> {
        let this = self.clone();
        self.conn
            .with_conn(move |conn| {
                // Before any other look: a newer build's file, or a Compact
                // or Lean file outside the board role, is refused untouched.
                let found = read_board_format(conn, this.role)?;
                if found == BoardFormat::Lean {
                    // A Lean file gets its own tables and nothing below: no
                    // Legacy table, rebuild, snapshot trigger, vector set-up,
                    // sweep or stamp. Its door looks before it writes, and
                    // writes only inside the upgrade guard's leave.
                    lean_door(conn, &UpgradeGuard)?;
                    this.record_board_format(found);
                    return Ok(());
                }
                #[cfg(test)]
                let steps_would_write = this.steps_would_write(conn)?;
                let mut stepped = None;
                // The format the probe read in its own transaction: a stamp
                // written since the first read above is the one recorded.
                let mut probed = found;
                hylla_sqlite::upgrade::guarded(
                    &mut *conn,
                    |conn| {
                        let (due, format) = this.schema_probe(conn)?;
                        probed = format;
                        Ok::<_, SqliteError>(due)
                    },
                    |conn, _due, leave| {
                        stepped = Some(this.schema_steps(conn, leave)?);
                        Ok(())
                    },
                )?;
                #[cfg(test)]
                this.check_schema_probe(conn, steps_would_write, stepped.is_some())?;
                this.record_board_format(stepped.unwrap_or(probed));
                // A write sweeps only what it closed, so an orphan an older
                // build left is retired here, once per open. After the stamp,
                // so its closes never take an upgrade's backfill time. It
                // repairs rows, not the format, so it runs at every open and
                // takes the write lock only when it has a row to retire. A row
                // it cannot repair, or any error that stops it, does not stop
                // the open; it is held as a warning.
                this.record_embedding_sweep_warning(crate::vector::embedding_sweep_at_open(
                    conn,
                    this.layout(),
                )?);
                Ok(())
            })
            .await
    }

    /// The schema steps, in order. Each looks before it writes, so a step the
    /// file no longer owes writes nothing. [`Self::schema_looks`] holds the
    /// same look for each step, and a step added here needs its look there.
    fn schema_steps(
        &self,
        conn: &mut Connection,
        _leave: &UpgradeLeave,
    ) -> Result<BoardFormat, SqliteError> {
        let format = read_board_format(conn, self.role)?;
        let layout = layout_of(format);
        // A file stamped Lean since the open's first read gets no Legacy
        // object: the steps stop before their first statement.
        refuse_lean(format, "the Legacy schema steps")?;
        // This build's indexes and triggers name the snapshot columns by
        // their current names, so an older file is renamed first.
        ensure_snapshot_column_names(conn)?;
        conn.execute_batch(SCHEMA_SQL.get(layout))?;
        ensure_enrichment_columns(conn)?;
        ensure_snapshot_version_scheme_column(conn)?;
        ensure_ingest_checkpoint_publication_columns(conn)?;
        ensure_veracity_columns(conn)?;
        ensure_edge_span_columns(conn)?;
        ensure_embedding_rejected_column(conn)?;
        ensure_external_calls_column(conn)?;
        ensure_split_label_columns(conn)?;
        ensure_structural_only_columns(conn)?;
        // The rebuilds run after every additive column, so a legacy table
        // already carries each column the full shape declares.
        ensure_nodes_uuid(conn)?;
        ensure_edge_span_check(conn)?;
        ensure_external_facts_time(conn)?;
        // Rebuilds replace the graph tables, so create their seek indexes after them.
        conn.execute_batch(HIGH_WATER_INDEX_SQL.get(layout))?;
        conn.execute_batch(OPEN_NODE_INDEX_SQL.get(layout))?;
        ensure_open_edge_into_index(conn, layout)?;
        conn.execute_batch(ENRICHMENT_INDEX_SQL)?;
        ensure_search_schema_for(conn, layout, format)?;
        self.ensure_vector_schema_ungated(conn, layout)?;
        for table in ["nodes", "edges"] {
            conn.execute_batch(&snapshot_trigger_sql(layout, table))?;
        }
        // A Compact file keeps its stamp; only a Legacy file is brought up
        // to the corpus version.
        if format == BoardFormat::Legacy {
            stamp_schema_version(conn, layout, self.role)?;
        }
        Ok(format)
    }

    /// Whether the open owes the file a schema step: the first step whose
    /// look finds something missing or old, or [`Probe::Current`]. Every
    /// look only reads, inside one deferred transaction, so all of them see
    /// one committed state and none takes the write lock. With it, the board
    /// format read inside that transaction.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooNew`] for a stamp this build cannot read; a
    /// vector width the steps would refuse, refused here the same way;
    /// [`SqliteError::Backend`] if a read fails.
    pub(crate) fn schema_probe(
        &self,
        conn: &Connection,
    ) -> Result<(Probe<&'static str>, BoardFormat), SqliteError> {
        let mut read_format = None;
        let due = probe_in_one_read(conn, |read| {
            let format = read_board_format(read, self.role)?;
            read_format = Some(format);
            first_due(read, self.schema_looks(format))
        })?;
        Ok((due, read_format.ok_or(SqliteError::BoardFormatUnread)?))
    }

    /// Each step of [`Self::schema_steps`] that can write, in its order, with
    /// the look that answers `true` when the step would write nothing. A look
    /// reads exactly what its step reads before it decides to write.
    pub(crate) fn schema_looks(&self, format: BoardFormat) -> Vec<(&'static str, SchemaLook<'_>)> {
        let role = self.role;
        let layout = layout_of(format);
        vec![
            (
                "snapshot column names",
                look(|conn| Ok(snapshot_column_renames(conn)?.is_empty())),
            ),
            (
                "core tables",
                look(move |conn| objects_current(conn, SCHEMA_SQL.get(layout))),
            ),
            (
                "enrichment columns",
                look(|conn| {
                    columns_present(
                        conn,
                        "nodes",
                        ENRICHMENT_COLUMNS.iter().map(|(name, _, _)| *name),
                    )
                }),
            ),
            (
                "snapshot_versions scheme column",
                look(|conn| has_column(conn, "snapshot_versions", "scheme")),
            ),
            (
                "checkpoint publication columns",
                look(|conn| {
                    columns_present(
                        conn,
                        "ingest_checkpoints",
                        INGEST_CHECKPOINT_PUBLICATION_COLUMNS
                            .iter()
                            .map(|(name, _)| *name),
                    )
                }),
            ),
            (
                "veracity columns",
                look(|conn| {
                    Ok(has_column(conn, "nodes", "veracity")?
                        && has_column(conn, "edges", "veracity")?)
                }),
            ),
            (
                "edge span columns",
                look(|conn| columns_present(conn, "edges", EDGE_SPAN_COLUMNS.iter().copied())),
            ),
            (
                "embedding_rejected column",
                look(|conn| has_column(conn, "nodes", "embedding_rejected")),
            ),
            (
                "external_calls_json column",
                look(|conn| has_column(conn, "nodes", "external_calls_json")),
            ),
            (
                "split_label_json columns",
                look(|conn| {
                    Ok(has_column(conn, "nodes", "split_label_json")?
                        && has_column(conn, "artifacts", "split_label_json")?)
                }),
            ),
            (
                "structural_only columns",
                look(|conn| {
                    Ok(has_column(conn, "nodes", "structural_only")?
                        && has_column(conn, "artifacts", "structural_only")?)
                }),
            ),
            ("nodes uuid", look(|conn| has_column(conn, "nodes", "uuid"))),
            ("edges span check", look(edges_checked)),
            (
                "external_facts time",
                look(|conn| has_column(conn, "external_facts", "uuid")),
            ),
            (
                "high-water indexes",
                look(move |conn| objects_current(conn, HIGH_WATER_INDEX_SQL.get(layout))),
            ),
            (
                "open node index",
                look(move |conn| objects_current(conn, OPEN_NODE_INDEX_SQL.get(layout))),
            ),
            (
                "open edge index",
                look(move |conn| open_edge_into_index_current(conn, layout)),
            ),
            (
                "enrichment indexes",
                look(|conn| objects_current(conn, ENRICHMENT_INDEX_SQL)),
            ),
            (
                "keyword index",
                look(move |conn| keyword_index_current(conn, layout, format)),
            ),
            (
                "vector index",
                look(move |conn| self.vector_schema_current(conn, layout)),
            ),
            (
                "snapshot triggers",
                look(move |conn| {
                    Ok(
                        objects_current(conn, &snapshot_trigger_sql(layout, "nodes"))?
                            && objects_current(conn, &snapshot_trigger_sql(layout, "edges"))?,
                    )
                }),
            ),
            (
                "schema stamp",
                look(move |conn| {
                    Ok(format != BoardFormat::Legacy
                        || read_schema_version(conn, role)? == CORPUS_SCHEMA_VERSION)
                }),
            ),
        ]
    }

    /// The schema version stamped on this file: 0 before this build first
    /// opened it, [`CORPUS_SCHEMA_VERSION`] after,
    /// [`WORK_FORMAT_COMPACT`] for a Compact board file, or
    /// [`WORK_FORMAT_LEAN`] for a Lean one.
    ///
    /// # Errors
    /// [`SqliteError::SchemaTooNew`] for a file a newer build wrote, or a
    /// Compact or Lean file outside the board role; [`SqliteError::Backend`]
    /// on a driver failure.
    pub async fn schema_version(&self) -> Result<i64, SqliteError> {
        let role = self.role;
        self.conn
            .with_read(move |conn| read_schema_version(conn, role))
            .await
    }

    /// The board format the last schema open found: the one answer every
    /// choice between the formats in this adapter and above it consults.
    /// `None` until [`ensure_schema`](Self::ensure_schema) or
    /// [`load_board_format`](Self::load_board_format) has read the stamp. A
    /// corpus file is always [`BoardFormat::Legacy`].
    #[must_use]
    pub fn board_format(&self) -> Option<BoardFormat> {
        match self.board_format.load(std::sync::atomic::Ordering::Acquire) {
            FORMAT_LEGACY => Some(BoardFormat::Legacy),
            FORMAT_COMPACT => Some(BoardFormat::Compact),
            FORMAT_LEAN => Some(BoardFormat::Lean),
            _ => None,
        }
    }

    /// Reads the stamp and records its format, with no DDL and no write:
    /// for a second handle on a file another handle's schema open already
    /// checked.
    ///
    /// # Errors
    /// As [`schema_version`](Self::schema_version).
    pub async fn load_board_format(&self) -> Result<BoardFormat, SqliteError> {
        let role = self.role;
        let format = self
            .conn
            .with_read(move |conn| read_board_format(conn, role))
            .await?;
        self.record_board_format(format);
        Ok(format)
    }

    /// The layout of the file's windows, from the stamp
    /// [`board_format`](Self::board_format) read. [`Layout::NullOpen`] until
    /// a schema open or a stamp read has run: no stamp this build reads keeps
    /// an open end any other way.
    pub(crate) fn layout(&self) -> Layout {
        self.board_format().map_or(Layout::NullOpen, layout_of)
    }

    fn record_board_format(&self, format: BoardFormat) {
        let stored = match format {
            BoardFormat::Legacy => FORMAT_LEGACY,
            BoardFormat::Compact => FORMAT_COMPACT,
            BoardFormat::Lean => FORMAT_LEAN,
        };
        self.board_format
            .store(stored, std::sync::atomic::Ordering::Release);
    }

    pub(crate) fn is_compact(&self) -> bool {
        self.board_format() == Some(BoardFormat::Compact)
    }

    /// Refuses `feature` on a Compact file, which has no storage for it yet,
    /// and on a Lean file, whose own path for it is not built.
    pub(crate) fn refuse_on_compact(&self, feature: &'static str) -> Result<(), SqliteError> {
        self.refuse_on_lean(feature)?;
        if self.is_compact() {
            return Err(SqliteError::NotBuiltForCompact { feature });
        }
        Ok(())
    }

    /// Refuses `feature` on a Lean file, whose own path for it is not built:
    /// a read that picks between the Legacy and Compact paths never reads a
    /// Lean file as either.
    pub(crate) fn refuse_on_lean(&self, feature: &'static str) -> Result<(), SqliteError> {
        if self.board_format() == Some(BoardFormat::Lean) {
            return Err(SqliteError::NotBuiltForLean { feature });
        }
        Ok(())
    }

    /// Refuses `feature` unless this file is Lean. A store whose format no
    /// schema open has read is refused too, never taken as either format.
    pub(crate) fn require_lean(&self, feature: &'static str) -> Result<(), SqliteError> {
        match self.board_format() {
            Some(BoardFormat::Lean) => Ok(()),
            Some(BoardFormat::Legacy | BoardFormat::Compact) => {
                Err(SqliteError::LeanOnly { feature })
            }
            None => Err(SqliteError::BoardFormatUnread),
        }
    }

    /// Refuses `feature` unless this file is Compact. A store whose format no
    /// schema open has read is refused too, never taken as either format.
    pub(crate) fn require_compact(&self, feature: &'static str) -> Result<(), SqliteError> {
        match self.board_format() {
            Some(BoardFormat::Compact) => Ok(()),
            Some(BoardFormat::Legacy) => Err(SqliteError::CompactOnly { feature }),
            Some(BoardFormat::Lean) => Err(SqliteError::NotBuiltForLean { feature }),
            None => Err(SqliteError::BoardFormatUnread),
        }
    }

    /// Refuses a Legacy projection read or write on a Compact file, as a store
    /// without the projection answers, and on a Lean file as not built for it.
    pub(crate) fn refuse_projection_on_compact(&self) -> Result<(), SqliteError> {
        self.refuse_on_lean("the board's receipt projection")?;
        if self.is_compact() {
            return Err(SqliteError::NoWorkProjectionOnCompact);
        }
        Ok(())
    }
}

impl SqliteStorage {
    /// Makes the board's receipt objects: on a Compact file its receipt
    /// table, on a Legacy one the receipt and addressed projections.
    ///
    /// # Errors
    /// [`SqliteError::NotBuiltForLean`] on a Lean file, read from the stamp,
    /// before any write; [`SqliteError::SchemaTooNew`] for a stamp this build
    /// does not know; storage failure.
    pub async fn ensure_work_receipt_schema(&self) -> Result<(), SqliteError> {
        const FEATURE: &str = "the board's receipt schema";
        let role = self.role;
        self.refuse_on_lean(FEATURE)?;
        let format = if self.is_compact() {
            BoardFormat::Compact
        } else {
            BoardFormat::Legacy
        };
        let layout = layout_of(format);
        self.conn
            .with_conn(move |conn| {
                // The stamp is read once here, before the set-up steps, and a
                // stamp this build does not know stops the set-up. A stamp
                // written after this read is not seen by the steps.
                refuse_lean(read_board_format(conn, role)?, FEATURE)?;
                #[cfg(test)]
                let checked = check::before_receipt_steps(conn, layout, format)?;
                hylla_sqlite::upgrade::guarded(
                    &mut *conn,
                    |conn| receipt_probe(conn, format),
                    |conn, _due, leave| receipt_steps(conn, layout, format, leave),
                )?;
                #[cfg(test)]
                check::after_receipt_steps(conn, format, checked)?;
                Ok(())
            })
            .await?;
        self.work_board_read_indexes
            .store(true, std::sync::atomic::Ordering::Release);
        // On a Compact file the projection flag stays unset: every board read
        // takes its projection-free path, and the embedding queue refuses.
        if format == BoardFormat::Legacy {
            self.work_projection_schema
                .store(true, std::sync::atomic::Ordering::Release);
        }
        Ok(())
    }
}

/// The receipt door's steps, in order: on a Compact file its receipt table
/// and notices table, on a Legacy one the receipt and addressed projections,
/// the embedding jobs and the embedding queue. Each looks before it writes,
/// so a step the file no longer owes writes nothing. [`receipt_looks`] holds
/// the same look for each step, and a step added here needs its look there.
pub(crate) fn receipt_steps(
    conn: &mut Connection,
    layout: Layout,
    format: BoardFormat,
    _leave: &UpgradeLeave,
) -> Result<(), SqliteError> {
    // Apart from the projection check: a file that lacks only these indexes
    // keeps its projections valid. The dropped name is a shape nothing reads,
    // which every card write would otherwise go on paying for.
    ensure_work_board_read_indexes(conn)?;
    if format == BoardFormat::Compact {
        // The bell's notices table and the receipt table are a Compact file's
        // alone; no Legacy projection is made here.
        conn.execute_batch(&compact_receipt_schema_sql())?;
        crate::work_notices::ensure_schema(conn)?;
    } else {
        ensure_work_receipt_projection(conn)?;
        crate::work_embedding_jobs::ensure_schema(conn)?;
        crate::board_embed_queue::ensure_board_embed_queue(conn, layout)?;
    }
    Ok(())
}

/// Whether the receipt door owes the file a step: the first step whose look
/// finds something missing or old, or [`Probe::Current`]. Every look only
/// reads, inside one deferred transaction, so none takes the write lock.
///
/// # Errors
/// [`SqliteError::Backend`] if a read fails.
pub(crate) fn receipt_probe(
    conn: &Connection,
    format: BoardFormat,
) -> Result<Probe<&'static str>, SqliteError> {
    probe_in_one_read(conn, |read| first_due(read, receipt_looks(format)))
}

/// Each step of [`receipt_steps`] for `format`, in its order, with the look
/// that answers `true` when the step would write nothing.
pub(crate) fn receipt_looks(format: BoardFormat) -> Vec<(&'static str, SchemaLook<'static>)> {
    let layout = layout_of(format);
    let mut looks = vec![(
        "board read indexes",
        look(|conn| objects_current(conn, &work_board_read_indexes_sql())),
    )];
    if format == BoardFormat::Compact {
        looks.push((
            "compact receipt tables",
            look(|conn| objects_current(conn, &compact_receipt_schema_sql())),
        ));
        looks.push((
            "notices table",
            look(|conn| objects_current(conn, crate::work_notices::TABLE_SQL)),
        ));
    } else {
        looks.push(("receipt projections", look(work_receipt_projection_current)));
        looks.push((
            "embedding jobs",
            look(crate::work_embedding_jobs::schema_current),
        ));
        looks.push((
            "embedding queue",
            look(move |conn| crate::board_embed_queue::current(conn, layout)),
        ));
    }
    looks
}

/// The first step whose look finds it due. A look runs only when every step
/// before it is done, so it may read what those steps make.
fn first_due(
    conn: &Connection,
    looks: Vec<(&'static str, SchemaLook<'_>)>,
) -> Result<Option<&'static str>, SqliteError> {
    for (step, current) in looks {
        if !current(conn)? {
            return Ok(Some(step));
        }
    }
    Ok(None)
}

/// Runs `first_due` inside one deferred read transaction, so every look sees
/// one committed state and none takes the write lock. A failed look keeps its
/// own error even when the rollback fails too.
pub(crate) fn probe_in_one_read(
    conn: &Connection,
    first_due: impl FnOnce(&Connection) -> Result<Option<&'static str>, SqliteError>,
) -> Result<Probe<&'static str>, SqliteError> {
    let read = conn.unchecked_transaction()?;
    let due = first_due(&read);
    let rolled_back = read.rollback();
    let due = due?;
    rolled_back?;
    Ok(due.map_or(Probe::Current, Probe::Due))
}

/// Whom a door asks for leave to change a stored format: the upgrade guard,
/// or in a test a stand-in that counts the asks or refuses them.
pub(crate) trait AskLeave {
    /// Runs `steps` inside a leave when `probe` finds the file due.
    ///
    /// # Errors
    /// Whatever `probe` or `steps` fail with, or the refusal of the leave.
    fn ask_leave(
        &self,
        conn: &mut Connection,
        probe: &dyn Fn(&Connection) -> Result<Probe<&'static str>, SqliteError>,
        steps: &mut dyn FnMut(&mut Connection, &UpgradeLeave) -> Result<(), SqliteError>,
    ) -> Result<(), SqliteError>;
}

/// The upgrade guard: [`hylla_sqlite::upgrade::guarded`].
pub(crate) struct UpgradeGuard;

impl AskLeave for UpgradeGuard {
    fn ask_leave(
        &self,
        conn: &mut Connection,
        probe: &dyn Fn(&Connection) -> Result<Probe<&'static str>, SqliteError>,
        steps: &mut dyn FnMut(&mut Connection, &UpgradeLeave) -> Result<(), SqliteError>,
    ) -> Result<(), SqliteError> {
        hylla_sqlite::upgrade::guarded(conn, probe, |conn, _due, leave| steps(conn, leave))
    }
}

/// A door that writes only behind `guard`. A file `probe` finds current is
/// left as it was: no write lock is taken and no leave is asked. A due file
/// has `steps` run inside the leave, and the guard probes it again first.
///
/// # Errors
/// Whatever `probe`, `guard` or `steps` fail with, unchanged.
pub(crate) fn door(
    conn: &mut Connection,
    guard: &dyn AskLeave,
    probe: &dyn Fn(&Connection) -> Result<Probe<&'static str>, SqliteError>,
    steps: &mut dyn FnMut(&mut Connection, &UpgradeLeave) -> Result<(), SqliteError>,
) -> Result<(), SqliteError> {
    if probe(conn)? == Probe::Current {
        return Ok(());
    }
    guard.ask_leave(conn, probe, steps)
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
/// that row. `snapshot_end IS NULL` as a partial index would lose a card moved after the
/// reader took its pin. The scale must be a literal: an index holds no bound value. A
/// test holds it to `Snapshot::SCALE`.
pub(crate) const WORK_LIVE_END: &str = "(CASE WHEN snapshot_end IS NULL OR snapshot_end % 1000000 <> 0 THEN 9223372036854775807 ELSE snapshot_end END)";

/// What makes a question a settings request. A row of bad JSON counts, so it reaches
/// the reader instead of disappearing as an ordinary question. A read must repeat this
/// text exactly to be allowed the partial index that holds it.
pub(crate) const WORK_QUESTION_IS_REQUEST: &str = "CASE WHEN json_valid(content) THEN json_extract(content, '$.settings_approval.state') = 'request' ELSE 1 END";

/// Finds a column's open cards, a card's open windows, a card's thread, a question's
/// answers and the settings requests with no read of any other card, closed version,
/// receipt or ordinary question. SQLite maintains these in the same write as the row, so
/// they have no ready state that could go stale. The edge indexes stay out of the corpus
/// schema: `idx_edges_into` is shared with every corpus edge write, and only the work
/// graph asks these.
fn ensure_work_board_read_indexes(conn: &Connection) -> Result<(), SqliteError> {
    conn.execute_batch(&work_board_read_indexes_sql())?;
    Ok(())
}

/// The read indexes of [`ensure_work_board_read_indexes`], every statement
/// `IF NOT EXISTS` or `IF EXISTS`, so a second open changes nothing.
pub(crate) fn work_board_read_indexes_sql() -> String {
    format!(
        "DROP INDEX IF EXISTS idx_work_card_place;
         CREATE INDEX IF NOT EXISTS idx_work_card_open_place ON nodes
         (scope_kind, artifact_id, branch, {WORK_CARD_PLACE}, {WORK_LIVE_END}, node_id, snapshot_start, snapshot_end)
         WHERE kind='work.card';
         CREATE INDEX IF NOT EXISTS idx_work_card_live ON nodes
         (scope_kind, artifact_id, branch, node_id, {WORK_LIVE_END}, snapshot_start, snapshot_end)
         WHERE kind='work.card';
         CREATE INDEX IF NOT EXISTS idx_work_on_into ON edges
         (scope_kind, artifact_id, branch, to_id, {WORK_LIVE_END}, from_id, snapshot_start, snapshot_end)
         WHERE relation_kind = 'on';
         CREATE INDEX IF NOT EXISTS idx_work_answers_into ON edges
         (scope_kind, artifact_id, branch, to_id, {WORK_LIVE_END}, from_id, snapshot_start, snapshot_end)
         WHERE relation_kind = 'answers';
         CREATE INDEX IF NOT EXISTS idx_work_requests ON nodes
         (scope_kind, artifact_id, branch, node_id, snapshot_start, snapshot_end)
         WHERE kind='work.question' AND {WORK_QUESTION_IS_REQUEST};"
    )
}

/// The `nodes` columns the work projections read: the scope and identity they key on,
/// the kind and content they decode, and the window they cover. An update of any other
/// column (an embedding, enrichment or review flag) changes no route or receipt, so the
/// projection triggers skip it and the projections stay valid.
pub(crate) const WORK_PROJECTION_NODE_COLUMNS: &str =
    "scope_kind, artifact_id, branch, node_id, kind, snapshot_start, snapshot_end, content";

/// The stored definition of trigger `name`, as `sqlite_master` holds it.
pub(crate) fn trigger_sql(conn: &Connection, name: &str) -> Result<Option<String>, SqliteError> {
    Ok(conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type='trigger' AND name=?",
            [name],
            |row| row.get(0),
        )
        .optional()?)
}

/// Every projection trigger as `(name, definition)`. A definition starts
/// `CREATE TRIGGER <name>` and ends at `END`, which is the exact text SQLite stores,
/// so an up-to-date file compares equal and the open writes nothing.
fn work_projection_triggers() -> Vec<(String, String)> {
    let mut triggers = Vec::with_capacity(9);
    let relevant = |reference: &str| {
        format!("{reference}.kind IN ('work.card','work.comment','work.question','work.answer')")
    };
    for (action, reference) in [("INSERT", "NEW"), ("DELETE", "OLD")] {
        let name = format!("work_addressed_nodes_{action}");
        triggers.push((name.clone(), format!(
            "CREATE TRIGGER {name} AFTER {action} ON nodes WHEN {} BEGIN
             INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation)
             VALUES({reference}.scope_kind,{reference}.artifact_id,{reference}.branch,1)
             ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET generation=generation+1,validated_generation=NULL;
             END", relevant(reference)
        )));
    }
    triggers.push(("work_addressed_nodes_UPDATE".to_owned(), format!(
        "CREATE TRIGGER work_addressed_nodes_UPDATE AFTER UPDATE OF {WORK_PROJECTION_NODE_COLUMNS} ON nodes WHEN ({}) OR ({}) BEGIN
         INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation)
         VALUES(OLD.scope_kind,OLD.artifact_id,OLD.branch,1)
         ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET generation=generation+1,validated_generation=NULL;
         INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation)
         SELECT NEW.scope_kind,NEW.artifact_id,NEW.branch,1
         WHERE OLD.scope_kind!=NEW.scope_kind OR OLD.artifact_id!=NEW.artifact_id OR OLD.branch!=NEW.branch
         ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET generation=generation+1,validated_generation=NULL;
         END", relevant("OLD"), relevant("NEW")
    )));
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
            let name = format!("work_receipt_{table}_{action}");
            triggers.push((name.clone(), format!(
                "CREATE TRIGGER {name}
                 AFTER {action} ON {table} WHEN {predicate} BEGIN
                 INSERT INTO work_receipt_projection_state (scope_kind,artifact_id,branch,generation)
                 VALUES ({reference}.scope_kind,{reference}.artifact_id,{reference}.branch,1)
                 ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE
                 SET generation=generation+1, validated_generation=NULL;
                 END"
            )));
        }
        // The edge trigger fires only for receipt_of edges, which are few, so it keeps
        // no column list and its definition stays the one older builds wrote.
        let columns = if table == "nodes" {
            format!(" OF {WORK_PROJECTION_NODE_COLUMNS}")
        } else {
            String::new()
        };
        let predicate = format!("({}) OR ({})", relevant("OLD"), relevant("NEW"));
        let name = format!("work_receipt_{table}_UPDATE");
        triggers.push((name.clone(), format!(
            "CREATE TRIGGER {name}
             AFTER UPDATE{columns} ON {table} WHEN {predicate} BEGIN
             INSERT INTO work_receipt_projection_state (scope_kind,artifact_id,branch,generation)
             VALUES (OLD.scope_kind,OLD.artifact_id,OLD.branch,1)
             ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE
             SET generation=generation+1, validated_generation=NULL;
             INSERT INTO work_receipt_projection_state (scope_kind,artifact_id,branch,generation)
             SELECT NEW.scope_kind,NEW.artifact_id,NEW.branch,1
             WHERE OLD.scope_kind != NEW.scope_kind OR OLD.artifact_id != NEW.artifact_id OR OLD.branch != NEW.branch
             ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE
             SET generation=generation+1, validated_generation=NULL;
             END"
        )));
    }
    triggers
}

/// Whether [`ensure_work_receipt_projection`] would write nothing: both
/// recipient indexes present and every projection trigger as written.
fn work_receipt_projection_current(conn: &Connection) -> Result<bool, SqliteError> {
    let indexed: bool = conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_work_receipt_recipient') AND EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='idx_work_addressed_recipient')",
        [], |row| row.get(0),
    )?;
    // A trigger that is missing, or that an older build wrote with another
    // definition, sends the file down the repair. An older build's open checks
    // trigger names only, so it keeps these definitions and the repair runs once
    // per file, not at every open of either build.
    let mut current = indexed;
    for (name, wanted) in &work_projection_triggers() {
        if !current {
            break;
        }
        current = trigger_sql(conn, name)?.as_deref() == Some(wanted.as_str());
    }
    Ok(current)
}

fn ensure_work_receipt_projection(conn: &mut Connection) -> Result<(), SqliteError> {
    if work_receipt_projection_current(conn)? {
        return Ok(());
    }
    let triggers = work_projection_triggers();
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
            snapshot_start INTEGER NOT NULL,
            recipient TEXT NOT NULL,
            PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
        );
        CREATE INDEX IF NOT EXISTS idx_work_receipt_recipient
            ON work_receipt_routes (scope_kind, artifact_id, branch, recipient, node_id, snapshot_start);",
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
            node_id TEXT NOT NULL, snapshot_start INTEGER NOT NULL, validation_content TEXT NOT NULL,
            PRIMARY KEY(scope_kind,artifact_id,branch,node_id,snapshot_start)
        );
        CREATE TABLE IF NOT EXISTS work_addressed_routes (
            uuid TEXT NOT NULL DEFAULT (lower(hex(randomblob(16)))),
            scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
            node_id TEXT NOT NULL, snapshot_start INTEGER NOT NULL, recipient TEXT NOT NULL,
            PRIMARY KEY(scope_kind,artifact_id,branch,node_id,snapshot_start,recipient)
        );
        CREATE INDEX IF NOT EXISTS idx_work_addressed_recipient ON work_addressed_routes
            (scope_kind,artifact_id,branch,recipient,node_id,snapshot_start);
        UPDATE work_addressed_projection_state SET generation=generation+1,validated_generation=NULL;"
    )?;
    for (name, definition) in &triggers {
        tx.execute_batch(&format!("DROP TRIGGER IF EXISTS {name}; {definition};"))?;
    }
    tx.commit()?;
    Ok(())
}

/// The Compact receipt table and the change floor, every statement
/// `IF NOT EXISTS` so a second open changes nothing.
///
/// `work_receipts` holds one row per (item, recipient): the first time of each
/// stage and `seq`, the change number of the row's latest stage. `seq` is a
/// committed band in the one rising sequence node and edge writes take, so a
/// receipt write moves the high-water mark. Keyed without a rowid because the
/// rows are small and the read by item seeks the leading key column; the
/// recipient index serves the read by recipient, and the `seq` index serves
/// the read of changes since a number and the `MAX(seq)` of the high-water
/// mark, each in one seek. The (recipient, seq) index serves a reader's
/// changes since its cursor, one seek per name it goes by, so another
/// recipient's rows cost it nothing. A Compact file is one board, so there is no scope
/// column. Each row carries a `uuid`, with no UNIQUE index, as on
/// `work_receipt_routes`.
///
/// `work_receipts_first_wins` keeps a recorded stage time, the key and a
/// number that never falls, for every write path. Equal numbers pass, because
/// one batch writes two stages of one row at one number.
///
/// `work_change_floor` is the highest number ever handed out to a row that is
/// gone, so the mark never falls when rows are removed and no number is used
/// twice. The delete trigger raises it for every removal path; the floor
/// trigger forbids lowering it.
///
/// No name here may match a Legacy receipt object: `work_receipt_*`,
/// `idx_work_receipt_recipient`.
pub(crate) fn compact_receipt_schema_sql() -> String {
    let scale = hylla_model::Snapshot::SCALE;
    let uuid = hylla_sqlite::uuid_v4_default!();
    format!(
        "CREATE TABLE IF NOT EXISTS work_receipts (
            item TEXT NOT NULL,
            recipient TEXT NOT NULL CHECK (length(recipient) > 0),
            delivered_at TEXT CHECK (delivered_at IS NULL OR length(delivered_at) > 0),
            received_at TEXT CHECK (received_at IS NULL OR length(received_at) > 0),
            pushed_at TEXT CHECK (pushed_at IS NULL OR length(pushed_at) > 0),
            seq INTEGER NOT NULL CHECK (seq > 0 AND seq % {scale} = 0),
            uuid TEXT NOT NULL {uuid},
            CHECK (delivered_at IS NOT NULL OR received_at IS NOT NULL OR pushed_at IS NOT NULL),
            PRIMARY KEY (item, recipient)
        ) WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS idx_work_receipts_recipient ON work_receipts (recipient);
        CREATE INDEX IF NOT EXISTS idx_work_receipts_seq ON work_receipts (seq);
        CREATE INDEX IF NOT EXISTS idx_work_receipts_recipient_seq ON work_receipts (recipient, seq);
        CREATE TRIGGER IF NOT EXISTS work_receipts_first_wins BEFORE UPDATE ON work_receipts
        WHEN (OLD.delivered_at IS NOT NULL AND NEW.delivered_at IS NOT OLD.delivered_at)
          OR (OLD.received_at IS NOT NULL AND NEW.received_at IS NOT OLD.received_at)
          OR (OLD.pushed_at IS NOT NULL AND NEW.pushed_at IS NOT OLD.pushed_at)
          OR NEW.seq < OLD.seq OR NEW.item IS NOT OLD.item OR NEW.recipient IS NOT OLD.recipient
        BEGIN SELECT RAISE(ABORT, 'a receipt stage keeps its first time'); END;
        CREATE TABLE IF NOT EXISTS work_change_floor (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            floor INTEGER NOT NULL CHECK (floor >= 0),
            uuid TEXT NOT NULL {uuid}
        );
        CREATE TRIGGER IF NOT EXISTS work_change_floor_never_falls BEFORE UPDATE ON work_change_floor
        WHEN NEW.floor < OLD.floor
        BEGIN SELECT RAISE(ABORT, 'the change floor never falls'); END;
        CREATE TRIGGER IF NOT EXISTS work_receipts_removed_raise_floor AFTER DELETE ON work_receipts
        BEGIN
            INSERT INTO work_change_floor (id, floor) VALUES (1, OLD.seq)
            ON CONFLICT (id) DO UPDATE SET floor = excluded.floor
            WHERE excluded.floor > work_change_floor.floor;
        END;"
    )
}

/// The tables a Lean board file holds beside the ones it shares with
/// Compact, every statement `IF NOT EXISTS` so a second open changes nothing.
///
/// - `nodes`: one row per card, comment, question, answer, assignment and
///   attachment, edited in place. `row` is an explicit rowid, so a full
///   `VACUUM` never renumbers what `board_text` keys on. `snapshot_start` is
///   the write that made the row, and `snapshot_end` is always NULL: an old
///   version lives in `board_change`, never as a closed row. `changed_seq`
///   is the last write that touched the row, indexed for the reads of what
///   changed since a write; `maker` is who made it. The other columns are
///   the Legacy row's, so one row decoder serves both shapes.
/// - `edges`: open links only, one row per link. A removed link is deleted
///   and leaves a `gone` row. `idx_edges_to` serves the "is it still
///   linked" read of a removal from the link's target end; the key serves
///   the source end.
/// - `board_place`: where a card sits. A move, pin or archive updates this
///   row alone. `saved_rank` is a base-62 key between its two neighbours, or
///   NULL once the card's next activity ends a saved order.
///   `idx_board_place_parent` serves the "is it still a parent" read of a
///   removal.
/// - `board_clock`: one row, `last`, the newest write number given out. It
///   is made with the table at 0, and the next write takes the committed
///   band after it. Its triggers refuse a fall, a second row (an
///   `INSERT OR REPLACE` too: a BEFORE INSERT trigger runs before the
///   conflict is resolved) and a delete; its CHECK keeps it a committed
///   number, a multiple of `Snapshot::SCALE`, so a converter that seeds it
///   from a working value rounds that value up to the next committed band.
///   Kept apart from
///   `work_change_floor`, which a deleted receipt raises.
/// - `board_change`: one row per item and field a write changes that a
///   person may want to see or undo, keyed by (write number, item, field):
///   one write, one number, as many rows as it changes fields. `patch`
///   turns the newer text into the older one; `whole` marks a row that holds
///   the older text whole; `text_hash` is the first 8 bytes of the SHA-256 of the text the
///   row rebuilds. `field` names come from `hylla_storage::LeanChangeField`
///   alone: a list in a CHECK would cost a rebuild of the whole table to
///   change. `at` is RFC 3339 text, at least its 20-character UTC form.
/// - `gone`: a trace of each deleted item or removed link, so a reader of
///   what changed since a write sees removals too. An item's trace is kept
///   under its node id, a link's under `hylla_storage::lean_link_trace_id`,
///   which no node id can equal.
const LEAN_TABLES_SQL: &str = concat!(
    "CREATE TABLE IF NOT EXISTS nodes (
    row INTEGER PRIMARY KEY,
    scope_kind TEXT NOT NULL,
    artifact_id TEXT NOT NULL,
    branch TEXT NOT NULL,
    node_id TEXT NOT NULL,
    kind TEXT NOT NULL,
    name TEXT NOT NULL,
    file_path TEXT,
    locator_json TEXT,
    snapshot_start INTEGER NOT NULL,
    snapshot_end INTEGER CHECK (snapshot_end IS NULL),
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
    changed_seq INTEGER NOT NULL,
    maker TEXT NOT NULL CHECK (length(maker) > 0),
    uuid TEXT NOT NULL UNIQUE ",
    hylla_sqlite::uuid_v4_default!(),
    ",
    UNIQUE (scope_kind, artifact_id, branch, node_id)
);
CREATE INDEX IF NOT EXISTS idx_nodes_changed_seq ON nodes (changed_seq);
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
    snapshot_start INTEGER NOT NULL,
    snapshot_end INTEGER CHECK (snapshot_end IS NULL),
    span_ordinal INTEGER,
    span_start INTEGER,
    span_end INTEGER,
    uuid TEXT NOT NULL UNIQUE ",
    hylla_sqlite::uuid_v4_default!(),
    ",
    CHECK (",
    edge_span_rule!(),
    "),
    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind)
);
CREATE INDEX IF NOT EXISTS idx_edges_to ON edges (scope_kind, artifact_id, branch, to_id);
CREATE TABLE IF NOT EXISTS board_place (
    card TEXT NOT NULL PRIMARY KEY,
    column TEXT NOT NULL CHECK (length(column) > 0),
    saved_rank TEXT CHECK (saved_rank IS NULL OR (length(saved_rank) > 0 AND saved_rank NOT GLOB '*[^0-9A-Za-z]*')),
    pinned INTEGER NOT NULL DEFAULT 0 CHECK (pinned IN (0, 1)),
    archived INTEGER NOT NULL DEFAULT 0 CHECK (archived IN (0, 1)),
    colour TEXT,
    parent TEXT
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_board_place_parent ON board_place (parent);
CREATE TABLE IF NOT EXISTS board_clock (
    id INTEGER PRIMARY KEY CHECK (id = 1),
    last INTEGER NOT NULL CHECK (last >= 0 AND last % 1000000 = 0)
);
INSERT INTO board_clock (id, last) SELECT 1, 0 WHERE NOT EXISTS (SELECT 1 FROM board_clock);
CREATE TRIGGER IF NOT EXISTS board_clock_never_falls BEFORE UPDATE ON board_clock
WHEN NEW.last < OLD.last
BEGIN SELECT RAISE(ABORT, 'the board clock never falls'); END;
CREATE TRIGGER IF NOT EXISTS board_clock_one_row BEFORE INSERT ON board_clock
WHEN EXISTS (SELECT 1 FROM board_clock)
BEGIN SELECT RAISE(ABORT, 'the board clock has one row'); END;
CREATE TRIGGER IF NOT EXISTS board_clock_kept BEFORE DELETE ON board_clock
BEGIN SELECT RAISE(ABORT, 'the board clock row is never deleted'); END;
CREATE TABLE IF NOT EXISTS board_change (
    seq INTEGER NOT NULL,
    item TEXT NOT NULL,
    at TEXT NOT NULL CHECK (length(at) >= 20),
    author TEXT NOT NULL CHECK (length(author) > 0),
    field TEXT NOT NULL CHECK (length(field) > 0),
    old_value TEXT,
    old_written_seq INTEGER,
    patch BLOB,
    whole INTEGER NOT NULL DEFAULT 0 CHECK (whole IN (0, 1)),
    text_hash BLOB CHECK (text_hash IS NULL OR length(text_hash) = 8),
    to_list TEXT,
    PRIMARY KEY (seq, item, field)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_board_change_item ON board_change (item, seq);
CREATE TABLE IF NOT EXISTS gone (
    id TEXT NOT NULL PRIMARY KEY,
    seq INTEGER NOT NULL,
    kind TEXT NOT NULL,
    card TEXT,
    column TEXT
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS idx_gone_seq ON gone (seq);"
);

/// Every object [`LEAN_TABLES_SQL`], the receipt table and the notices table
/// make, by name: a file holding them all takes no lock at open.
const LEAN_OWN_OBJECTS: [&str; 23] = [
    "nodes",
    "idx_nodes_changed_seq",
    "edges",
    "idx_edges_to",
    "board_place",
    "idx_board_place_parent",
    "board_clock",
    "board_clock_never_falls",
    "board_clock_one_row",
    "board_clock_kept",
    "board_change",
    "idx_board_change_item",
    "gone",
    "idx_gone_seq",
    "work_receipts",
    "idx_work_receipts_recipient",
    "idx_work_receipts_seq",
    "idx_work_receipts_recipient_seq",
    "work_receipts_first_wins",
    "work_change_floor",
    "work_change_floor_never_falls",
    "work_receipts_removed_raise_floor",
    "work_notices",
];

/// The Lean door: a Lean file's tables are made only inside `guard`'s
/// leave, and a file that holds them all is left as it was.
///
/// # Errors
/// As [`ensure_lean_schema`], or the guard's refusal.
pub(crate) fn lean_door(conn: &mut Connection, guard: &dyn AskLeave) -> Result<(), SqliteError> {
    let layout = layout_of(BoardFormat::Lean);
    door(
        conn,
        guard,
        &|conn| lean_probe(conn, layout),
        &mut |conn, leave| ensure_lean_schema(conn, layout, leave),
    )
}

/// Whether the Lean door owes the file its tables. It only reads, inside one
/// deferred transaction, so it takes no write lock.
///
/// # Errors
/// [`SqliteError::Backend`] if a read fails.
pub(crate) fn lean_probe(
    conn: &Connection,
    layout: Layout,
) -> Result<Probe<&'static str>, SqliteError> {
    probe_in_one_read(conn, |read| {
        Ok((!keyword_index_current(read, layout, BoardFormat::Lean)?).then_some("lean tables"))
    })
}

/// Makes a Lean file's tables: its own (`LEAN_TABLES_SQL`), the receipt
/// table, change floor and notices table it shares with Compact, then the
/// keyword index and embedding queue, whose triggers sit on its `nodes`. No
/// Legacy object is made: no corpus table, `snapshots`, snapshot trigger,
/// `nodes_fts` or receipt projection. A file that holds every object of
/// its own takes no lock; otherwise one immediate transaction makes them, so
/// a file whose `nodes` is not Lean-shaped fails the index on `changed_seq`
/// and is left as it was.
pub(crate) fn ensure_lean_schema(
    conn: &mut Connection,
    layout: Layout,
    _leave: &UpgradeLeave,
) -> Result<(), SqliteError> {
    if !lean_objects_present(conn)? {
        let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch(LEAN_TABLES_SQL)?;
        tx.execute_batch(&compact_receipt_schema_sql())?;
        crate::work_notices::ensure_schema(&tx)?;
        tx.commit()?;
    }
    crate::board_text::ensure_board_text(conn, layout)?;
    crate::board_embed_queue::ensure_board_embed_queue(conn, layout)
}

fn lean_objects_present(conn: &Connection) -> Result<bool, SqliteError> {
    let mut stmt = conn.prepare("SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = ?1)")?;
    for name in LEAN_OWN_OBJECTS {
        if !stmt.query_row([name], |row| row.get::<_, bool>(0))? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The keyword index the file's format keeps. A Legacy file gets today's
/// external-content index, repaired or rebuilt as before. A Compact file keeps
/// no Legacy index at all, so nothing here creates, drops or rebuilds one;
/// its plain-text index is created here. A Lean file's index is part of its
/// tables, so this door makes them as its open does.
pub(crate) fn ensure_search_schema_for(
    conn: &mut Connection,
    layout: Layout,
    format: BoardFormat,
) -> Result<(), SqliteError> {
    match format {
        BoardFormat::Legacy => SqliteStorage::ensure_search_schema_ungated(conn),
        BoardFormat::Compact => {
            crate::board_text::ensure_board_text(conn, layout)?;
            crate::board_embed_queue::ensure_board_embed_queue(conn, layout)
        }
        BoardFormat::Lean => lean_door(conn, &UpgradeGuard),
    }
}

/// Whether [`ensure_search_schema_for`] would write nothing on a file of
/// `format`.
fn keyword_index_current(
    conn: &Connection,
    layout: Layout,
    format: BoardFormat,
) -> Result<bool, SqliteError> {
    match format {
        BoardFormat::Legacy => crate::search::search_schema_current(conn),
        BoardFormat::Compact => Ok(crate::board_text::current(conn, layout)?
            && crate::board_embed_queue::current(conn, layout)?),
        BoardFormat::Lean => Ok(lean_objects_present(conn)?
            && crate::board_text::current(conn, layout)?
            && crate::board_embed_queue::current(conn, layout)?),
    }
}

/// Opens an immediate transaction and reads the file's stamp inside it, so
/// the format check and the writes it permits share one write lock. Every
/// write after the open starts here: a stamp a newer build wrote since the
/// open is refused before the first statement, and so is a Lean file, as
/// every write here is shaped for a Legacy or Compact one. The Lean write
/// opens through [`begin_lean_write`] instead.
///
/// # Errors
/// [`SqliteError::SchemaTooNew`] for a stamp this build does not know in
/// `role`, and [`SqliteError::NotBuiltForLean`] for a Lean file, each with
/// the transaction rolled back; [`SqliteError::Backend`] when the lock or
/// the read fails.
pub(crate) fn begin_checked_write(
    conn: &mut Connection,
    role: StoreRole,
) -> Result<(rusqlite::Transaction<'_>, BoardFormat), SqliteError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let format = refuse_lean(read_board_format(&tx, role)?, "a board write")?;
    Ok((tx, format))
}

/// Opens an immediate transaction and reads the file's stamp inside it, as
/// [`begin_checked_write`] does, for the Lean write alone: the transaction is
/// handed out only on a Lean file, so a Lean write never lands in a Legacy
/// or Compact one, even one restamped since the open.
///
/// # Errors
/// [`SqliteError::LeanOnly`] for a Legacy or Compact file and
/// [`SqliteError::SchemaTooNew`] for a stamp this build does not know in
/// `role`, each with the transaction rolled back; [`SqliteError::Backend`]
/// when the lock or the read fails.
pub(crate) fn begin_lean_write(
    conn: &mut Connection,
    role: StoreRole,
) -> Result<rusqlite::Transaction<'_>, SqliteError> {
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    match read_board_format(&tx, role)? {
        BoardFormat::Lean => Ok(tx),
        BoardFormat::Legacy | BoardFormat::Compact => Err(SqliteError::LeanOnly {
            feature: "a Lean board write",
        }),
    }
}

/// `format`, or [`SqliteError::NotBuiltForLean`] naming `feature` when it is
/// Lean: for a door whose every step is shaped for a Legacy or Compact file.
pub(crate) fn refuse_lean(
    format: BoardFormat,
    feature: &'static str,
) -> Result<BoardFormat, SqliteError> {
    if format == BoardFormat::Lean {
        return Err(SqliteError::NotBuiltForLean { feature });
    }
    Ok(format)
}

/// Reads `PRAGMA user_version` and decides the file's format, refusing a
/// stamp this build cannot read before any DDL.
///
/// At or below [`CORPUS_SCHEMA_VERSION`]: Legacy, in either role. Exactly
/// [`WORK_FORMAT_COMPACT`] in the work role: Compact. Exactly
/// [`WORK_FORMAT_LEAN`] in the work role: Lean. Anything else, and Compact or
/// Lean in the corpus role, is [`SqliteError::SchemaTooNew`], naming the
/// newest stamp the role reads: [`WORK_FORMAT_LEAN`] in the work role,
/// [`CORPUS_SCHEMA_VERSION`] in the corpus role.
pub(crate) fn read_board_format(
    conn: &Connection,
    role: StoreRole,
) -> Result<BoardFormat, SqliteError> {
    let found: i64 = conn.query_row("PRAGMA user_version", (), |row| row.get(0))?;
    format_of_stamp(found, role)
}

/// The layout of a file's windows in `format`, the format its stamp names.
/// Every format this build reads keeps an open end as NULL.
pub(crate) fn layout_of(format: BoardFormat) -> Layout {
    match format {
        BoardFormat::Legacy | BoardFormat::Compact | BoardFormat::Lean => Layout::NullOpen,
    }
}

fn format_of_stamp(found: i64, role: StoreRole) -> Result<BoardFormat, SqliteError> {
    if found <= CORPUS_SCHEMA_VERSION {
        return Ok(BoardFormat::Legacy);
    }
    match role {
        StoreRole::Work if found == WORK_FORMAT_COMPACT => Ok(BoardFormat::Compact),
        StoreRole::Work if found == WORK_FORMAT_LEAN => Ok(BoardFormat::Lean),
        StoreRole::Work => Err(SqliteError::SchemaTooNew {
            found,
            supported: WORK_FORMAT_LEAN,
        }),
        StoreRole::Corpus => Err(SqliteError::SchemaTooNew {
            found,
            supported: CORPUS_SCHEMA_VERSION,
        }),
    }
}

/// Reads `PRAGMA user_version`, refusing a stamp this build cannot read in
/// `role`.
fn read_schema_version(conn: &Connection, role: StoreRole) -> Result<i64, SqliteError> {
    let found: i64 = conn.query_row("PRAGMA user_version", (), |row| row.get(0))?;
    format_of_stamp(found, role)?;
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
///    to its full shape, minting one per existing row and keeping each rowid;
/// 3. every semver release number stored bit-packed that the decimal form
///    holds becomes the decimal number ([`convert_semver_bitpack`]); one it
///    cannot hold is left, and the open prints one warning line naming how
///    many and in which table. It runs before step 2's rebuilds: the full
///    shape of `ingest_checkpoints` refuses the bit-packed token unless this
///    step left a checkpoint.
///
/// Version 4's step, the rename of the snapshot columns, runs before the open's
/// other DDL ([`ensure_snapshot_column_names`]), which stamps a file at
/// version 3 itself; here a file below 3 is stamped after its other steps.
///
/// A file already at its version takes no lock. Otherwise the version is read
/// again under the write lock, so two handles opening one legacy file cannot
/// both run them.
///
/// A file another handle stamped Compact or Lean meanwhile keeps that stamp:
/// every stamp this build reads above the corpus version is a board format's,
/// and is never lowered.
fn stamp_schema_version(
    conn: &mut Connection,
    layout: Layout,
    role: StoreRole,
) -> Result<(), SqliteError> {
    let found = read_schema_version(conn, role)?;
    if found >= CORPUS_SCHEMA_VERSION {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let found = read_schema_version(&tx, role)?;
    if found >= CORPUS_SCHEMA_VERSION {
        return Ok(tx.commit()?);
    }
    if found < 1 {
        backfill_snapshot_times(&tx, layout, &hylla_sqlite::utc::now()?)?;
    }
    let left_warning = if found < 3 {
        semver_left_warning(&convert_semver_bitpack(&tx)?)
    } else {
        None
    };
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
    tx.commit()?;
    if let Some(warning) = left_warning {
        eprintln!("{warning}");
    }
    Ok(())
}

/// The scheme token a semver release number was stored under while it was
/// bit-packed: `major << 42 | minor << 21 | patch`, 21 bits each. A row the
/// version 3 step left keeps it; no write path binds it.
pub(crate) const SEMVER_BITPACK_TOKEN: &str = "semver_bitpack";

/// The width of one bit-packed semver part.
const BITPACK_FIELD_BITS: u32 = 21;

/// The SQL that reads part `shift` (0 for the patch) of the bit-packed
/// number in `column`.
fn bitpack_part_sql(column: &str, shift: u32) -> String {
    let mask = (1_i64 << BITPACK_FIELD_BITS) - 1;
    format!("(({column} >> {}) & {mask})", shift * BITPACK_FIELD_BITS)
}

/// The SQL that turns the bit-packed number in `column` into the decimal
/// number [`hylla_model::Version::from_semver`] makes.
fn bitpack_to_decimal_sql(column: &str) -> String {
    format!(
        "({} * {} + {} * {} + {})",
        bitpack_part_sql(column, 2),
        hylla_model::Version::MAJOR_SCALE,
        bitpack_part_sql(column, 1),
        hylla_model::Version::MINOR_SCALE,
        bitpack_part_sql(column, 0),
    )
}

/// The SQL that is true when the bit-packed number in `column` has no
/// decimal number: below zero, or a major or a minor over its limit. A
/// bit-packed patch is always below its limit.
fn bitpack_unconvertible_sql(column: &str) -> String {
    format!(
        "({column} IS NOT NULL AND ({column} < 0 OR {} > {} OR {} > {}))",
        bitpack_part_sql(column, 2),
        hylla_model::Version::MAX_MAJOR,
        bitpack_part_sql(column, 1),
        hylla_model::Version::MAX_MINOR,
    )
}

/// The release `major.minor.patch` the bit-packed number `packed` holds.
fn bitpack_dotted(packed: i64) -> String {
    let mask = (1_i64 << BITPACK_FIELD_BITS) - 1;
    let part = |shift: u32| (packed >> (shift * BITPACK_FIELD_BITS)) & mask;
    format!("{}.{}.{}", part(2), part(1), part(0))
}

/// What a reader says of a `table` row that still holds the bit-packed
/// number `packed`: the version 3 step left it because the decimal form
/// cannot hold it, and this build reads only the decimal form.
pub(crate) fn unreadable_bitpack_detail(
    table: &str,
    artifact: &hylla_model::ArtifactRef,
    snapshot: i64,
    packed: i64,
) -> String {
    format!(
        "{table} row of artifact {} branch {} snapshot {snapshot} holds release {} in the \
         bit-packed form (scheme `{SEMVER_BITPACK_TOKEN}`, number {packed}); this build reads \
         only the decimal release number, which holds a major up to {} and a minor up to {}, \
         so it cannot read this row",
        artifact.artifact_id,
        artifact.branch,
        bitpack_dotted(packed),
        hylla_model::Version::MAX_MAJOR,
        hylla_model::Version::MAX_MINOR,
    )
}

/// How many rows of each table the version 3 step left bit-packed.
type SemverLeft = [(&'static str, i64); 2];

/// The one warning line an open prints when the version 3 step left rows
/// bit-packed, naming how many and in which table; `None` when it left none.
fn semver_left_warning(left: &SemverLeft) -> Option<String> {
    let total: i64 = left.iter().map(|(_, count)| count).sum();
    if total == 0 {
        return None;
    }
    let tables = left
        .iter()
        .filter(|(_, count)| *count > 0)
        .map(|(table, count)| format!("{count} in {table}"))
        .collect::<Vec<_>>()
        .join(", ");
    Some(format!(
        "hylla: WARNING: the store's upgrade to version 3 left {total} stored semver release \
         numbers bit-packed ({tables}): the decimal release number holds a major up to {} and \
         a minor up to {}; every other row was converted, and reading a left row refuses, \
         naming its artifact, branch, snapshot and release",
        hylla_model::Version::MAX_MAJOR,
        hylla_model::Version::MAX_MINOR,
    ))
}

/// `ingest_checkpoints`' full shape with a CHECK that also admits
/// [`SEMVER_BITPACK_TOKEN`], for a file whose version 3 step left a
/// checkpoint bit-packed: the rebuild must keep that row as it is.
fn ingest_checkpoints_columns_keeping_bitpack() -> String {
    ingest_checkpoints_columns!().replacen(
        "IN ('semver_decimal', 'git_ordinal')",
        &format!("IN ('semver_decimal', 'git_ordinal', '{SEMVER_BITPACK_TOKEN}')"),
        1,
    )
}

/// Converts every bit-packed semver release number in `snapshot_versions`
/// and `ingest_checkpoints` that the decimal form can hold to the decimal
/// number, inside the caller's transaction, and rebuilds `ingest_checkpoints`
/// to the CHECK that names `semver_decimal` when its stored CHECK does not.
///
/// The conversion keeps every part, so nothing is lost. A number the decimal
/// form cannot hold is left as it is, number and token, so one such row never
/// stops the open; the readers refuse it when it is read
/// ([`unreadable_bitpack_detail`]). When a checkpoint is left, the rebuilt
/// CHECK admits its token too ([`ingest_checkpoints_columns_keeping_bitpack`]).
///
/// Returns how many rows of each table were left.
///
/// # Errors
/// As [`rebuild_table`], or [`SqliteError::Backend`] on a driver failure.
fn convert_semver_bitpack(tx: &Connection) -> Result<SemverLeft, SqliteError> {
    let left_sql = |version: &str, scheme: &str| {
        format!(
            "{scheme} = '{SEMVER_BITPACK_TOKEN}' AND {}",
            bitpack_unconvertible_sql(version)
        )
    };
    let convertible_sql = |version: &str, scheme: &str| {
        format!(
            "{scheme} = '{SEMVER_BITPACK_TOKEN}' AND NOT {}",
            bitpack_unconvertible_sql(version)
        )
    };
    let count_left = |table: &str, version: &str, scheme: &str| -> Result<i64, SqliteError> {
        Ok(tx.query_row(
            &format!(
                "SELECT count(*) FROM {table} WHERE {}",
                left_sql(version, scheme)
            ),
            (),
            |row| row.get(0),
        )?)
    };
    let left = [
        (
            "snapshot_versions",
            count_left("snapshot_versions", "version", "scheme")?,
        ),
        (
            "ingest_checkpoints",
            count_left(
                "ingest_checkpoints",
                "publication_mapping_version",
                "publication_mapping_scheme",
            )?,
        ),
    ];
    let decimal = hylla_model::VersionScheme::SemverDecimal.as_str();
    tx.execute(
        &format!(
            "UPDATE snapshot_versions SET version = {}, scheme = ?1 WHERE {}",
            bitpack_to_decimal_sql("version"),
            convertible_sql("version", "scheme"),
        ),
        [decimal],
    )?;
    let checks_decimal: bool = tx.query_row(
        "SELECT instr(sql, ?1) > 0 FROM sqlite_master WHERE type = 'table' AND name = 'ingest_checkpoints'",
        [format!("'{decimal}'")],
        |row| row.get(0),
    )?;
    let checkpoint_convertible =
        convertible_sql("publication_mapping_version", "publication_mapping_scheme");
    if checks_decimal {
        tx.execute(
            &format!(
                "UPDATE ingest_checkpoints SET publication_mapping_version = {},
                     publication_mapping_scheme = ?1
                 WHERE {checkpoint_convertible}",
                bitpack_to_decimal_sql("publication_mapping_version"),
            ),
            [decimal],
        )?;
        return Ok(left);
    }
    let version = format!(
        "CASE WHEN {checkpoint_convertible} THEN {} ELSE publication_mapping_version END",
        bitpack_to_decimal_sql("publication_mapping_version"),
    );
    let scheme = format!(
        "CASE WHEN {checkpoint_convertible} THEN '{decimal}' ELSE publication_mapping_scheme END",
    );
    let columns_ddl = if left[1].1 > 0 {
        ingest_checkpoints_columns_keeping_bitpack()
    } else {
        ingest_checkpoints_columns!().to_owned()
    };
    rebuild_table(
        tx,
        "ingest_checkpoints",
        "ingest_checkpoints_semver_rebuild",
        &columns_ddl,
        &[
            ("publication_mapping_version", version.as_str()),
            ("publication_mapping_scheme", scheme.as_str()),
        ],
    )?;
    Ok(left)
}

/// Dates every snapshot a window already names, as `backfilled`, at
/// [`backfilled_time`] of the upgrade running at `upgraded_at`.
fn backfill_snapshot_times(
    tx: &Connection,
    layout: Layout,
    upgraded_at: &str,
) -> Result<(), SqliteError> {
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
        tx.execute(&backfill_snapshot_times_sql(layout, table), [seen.as_str()])?;
    }
    Ok(())
}

/// Dates, at `?1`, every snapshot a window of `table` names and
/// `snapshots` lacks: each start, and each end of a closed window.
pub(crate) fn backfill_snapshot_times_sql(layout: Layout, table: &str) -> String {
    format!(
        concat!(
            "INSERT INTO snapshots
                     (scope_kind, artifact_id, branch, snapshot, created_at, backfilled)
                 SELECT scope_kind, artifact_id, branch, snapshot, ?1, 1 FROM (
                     SELECT scope_kind, artifact_id, branch, snapshot_start AS snapshot
                         FROM {table}
                     UNION
                     SELECT scope_kind, artifact_id, branch, snapshot_end
                         FROM {table} WHERE ",
            "{closed}",
            "
                 ) AS named
                 WHERE NOT EXISTS (
                     SELECT 1 FROM snapshots AS s
                     WHERE s.scope_kind = named.scope_kind AND s.artifact_id = named.artifact_id
                       AND s.branch = named.branch AND s.snapshot = named.snapshot)"
        ),
        table = table,
        closed = in_layout!(layout, |w| w::closed!())
    )
}

/// The time given a snapshot made before times were recorded: one second
/// before the upgrade that found it, so it sorts before every
/// snapshot the upgraded file goes on to make, never level with one.
///
/// # Errors
/// [`SqliteError::Time`] when `upgraded_at` is not the stored form, or lies
/// within a second of the earliest storable instant.
fn backfilled_time(upgraded_at: &str) -> Result<String, SqliteError> {
    let upgraded_ms = hylla_sqlite::utc::parse_ms(upgraded_at)?;
    Ok(hylla_sqlite::utc::format_ms(upgraded_ms - 1_000)?)
}

/// The tables whose rows name a snapshot window by its start, and by its end
/// where the table holds one.
const SNAPSHOT_COLUMN_TABLES: [&str; 9] = [
    "nodes",
    "edges",
    "node_embeddings",
    "summary_replacements_due",
    "work_receipt_routes",
    "work_addressed_versions",
    "work_addressed_routes",
    "board_embed_queue",
    "work_embedding_coverage",
];

/// Each snapshot window column's name before version 4, and its name now.
const SNAPSHOT_COLUMN_RENAMES: [(&str, &str); 2] = [
    ("version_start", "snapshot_start"),
    ("version_end", "snapshot_end"),
];

/// Renames the snapshot window columns of a file written before version 4,
/// `version_start` and `version_end`, to `snapshot_start` and `snapshot_end`,
/// in every table of [`SNAPSHOT_COLUMN_TABLES`] the file holds.
///
/// `ALTER TABLE … RENAME COLUMN` rewrites each key, index and trigger that
/// names the column in place, so the stored text reads as this build writes it
/// and no row is copied. A column is renamed only while its table holds no
/// column of the new name, so a current file finds nothing to do.
///
/// It runs before any other DDL of the open, because this build's indexes and
/// triggers name the new columns, and outside [`stamp_schema_version`], whose
/// steps run after them. A file stamped version 3 owes no other step, so the
/// same transaction stamps it version 4: a build that knows only version 3
/// then refuses the renamed file, even when the rest of this open fails. A file
/// below 3 keeps its stamp, so [`stamp_schema_version`] still runs its owed
/// steps; a Compact file is never below 4. A file with nothing to rename takes
/// no lock; one with something is read again under the write lock, so two
/// handles cannot both rename it.
///
/// # Errors
/// [`SqliteError::Backend`] on any SQL failure; the file is left unchanged.
pub(crate) fn ensure_snapshot_column_names(conn: &mut Connection) -> Result<(), SqliteError> {
    if snapshot_column_renames(conn)?.is_empty() {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    for (table, old, new) in snapshot_column_renames(&tx)? {
        tx.execute(
            &format!("ALTER TABLE {table} RENAME COLUMN {old} TO {new}"),
            (),
        )?;
    }
    let found: i64 = tx.query_row("PRAGMA user_version", (), |row| row.get(0))?;
    if found == CORPUS_SCHEMA_VERSION - 1 {
        // `PRAGMA user_version` takes no bound parameter; the value is this
        // crate's own constant.
        tx.execute_batch(&format!("PRAGMA user_version = {CORPUS_SCHEMA_VERSION}"))?;
    }
    Ok(tx.commit()?)
}

/// Each `(table, old name, new name)` rename [`ensure_snapshot_column_names`]
/// still owes this file.
pub(crate) fn snapshot_column_renames(
    conn: &Connection,
) -> Result<Vec<(&'static str, &'static str, &'static str)>, SqliteError> {
    let mut renames = Vec::new();
    for table in SNAPSHOT_COLUMN_TABLES {
        // An absent table has no columns, and so owes nothing.
        let columns = table_columns(conn, table)?;
        for (old, new) in SNAPSHOT_COLUMN_RENAMES {
            if columns.iter().any(|c| c == old) && !columns.iter().any(|c| c == new) {
                renames.push((table, old, new));
            }
        }
    }
    Ok(renames)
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
    // A table that has the column takes no lock; one without it is checked
    // again under the lock, so two handles cannot both rebuild it.
    if has_column(conn, "nodes", "uuid")? {
        return Ok(());
    }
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
    // As `ensure_nodes_uuid`: no lock once the column is there.
    if has_column(conn, "external_facts", "uuid")? {
        return Ok(());
    }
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
/// `scheme` discriminator column. Fresh databases already carry it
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
/// nullable `veracity REAL` column (weighted-graph ruling).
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
    // A checked table takes no lock; any other is checked again under it, so
    // two handles cannot both rebuild it.
    if edges_checked(conn)? {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if edges_checked(&tx)? {
        return Ok(());
    }

    {
        let mut stmt = tx.prepare(concat!(
            "SELECT scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                            relation_kind, snapshot_start, span_ordinal, span_start, span_end
                         FROM edges WHERE NOT (",
            edge_span_rule!(),
            ") LIMIT 1"
        ))?;
        let mut rows = stmt.query(())?;
        if let Some(row) = rows.next()? {
            return Err(SqliteError::CorruptRow(format!(
                "edges row has a partial span, so the span CHECK cannot be added: \
                     scope_kind={} artifact_id={} branch={} from_id={} to_id={} \
                     edge_family={} relation_kind={} snapshot_start={} \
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

/// Whether `edges` already carries the span CHECK and the `uuid` column.
///
/// # Errors
/// [`SqliteError::CorruptRow`] when the table is missing.
fn edges_checked(conn: &Connection) -> Result<bool, SqliteError> {
    let table_sql: String = {
        let mut stmt =
            conn.prepare("SELECT sql FROM sqlite_master WHERE type = 'table' AND name = 'edges'")?;
        let mut rows = stmt.query(())?;
        match rows.next()? {
            Some(row) => row.get(0)?,
            None => return Err(SqliteError::CorruptRow("edges table is missing".into())),
        }
    };
    Ok(table_sql.contains(EDGE_SPAN_CHECK_SQL) && has_column(conn, "edges", "uuid")?)
}

/// Writes [`OPEN_EDGE_INTO_INDEX_SQL`] when the file holds no index of that
/// name or another definition under it, such as one keyed on the whole edge
/// identity. A build that creates the index with `IF NOT EXISTS` keeps
/// whatever definition it finds.
///
/// One immediate transaction, checked again under the lock, so two handles
/// opening one file cannot both write it.
///
/// # Errors
/// [`SqliteError::Backend`] on any SQL failure.
fn ensure_open_edge_into_index(conn: &mut Connection, layout: Layout) -> Result<(), SqliteError> {
    if open_edge_into_index_current(conn, layout)? {
        return Ok(());
    }
    let tx = conn.transaction_with_behavior(TransactionBehavior::Immediate)?;
    if open_edge_into_index_current(&tx, layout)? {
        return Ok(());
    }
    tx.execute_batch(&format!(
        "DROP INDEX IF EXISTS {OPEN_EDGE_INTO_INDEX};\n{};",
        OPEN_EDGE_INTO_INDEX_SQL.get(layout)
    ))?;
    tx.commit()?;
    Ok(())
}

/// Whether the stored definition of [`OPEN_EDGE_INTO_INDEX`] is this build's.
fn open_edge_into_index_current(conn: &Connection, layout: Layout) -> Result<bool, SqliteError> {
    let stored: Option<String> = conn
        .query_row(
            "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
            [OPEN_EDGE_INTO_INDEX],
            |row| row.get(0),
        )
        .optional()?;
    Ok(stored.as_deref() == Some(OPEN_EDGE_INTO_INDEX_SQL.get(layout)))
}

/// Additively grows a pre-existing `nodes` table with the
/// `embedding_rejected INTEGER NOT NULL DEFAULT 0` column (E4C-0 — the
/// queryable "over-cap embed rejected" flag). Fresh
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
/// nullable `split_label_json` column. Touches no row:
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
/// `structural_only` flag. Every row written before the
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
/// (historical rows never re-upsert at the same `snapshot_start`, so the
/// drift is permanent, not self-healing) — silently returning wrong filter
/// results and falsifying the schema doc's "can never drift" claim. Each
/// added column is therefore backfilled via `json_extract(enrichment_json,
/// <path>)`, mirroring [`crate::apply`]'s projection exactly (see
/// [`ENRICHMENT_COLUMNS`]). Only ADDED columns are backfilled — a column
/// that already existed carries live upsert-written values that must not be
/// clobbered.
///
/// The added columns and their fill commit together, in one savepoint: the
/// step's look sees only whether the columns exist, so columns that outlived
/// a failed fill would stay empty for good.
///
/// # Errors
/// Returns [`SqliteError::Backend`] if the `pragma_table_info` query, any
/// `ALTER TABLE`, or the backfill `UPDATE` fails; then no column is added.
fn ensure_enrichment_columns(conn: &mut Connection) -> Result<(), SqliteError> {
    let conn = conn.savepoint()?;
    let existing: std::collections::HashSet<String> =
        table_columns(&conn, "nodes")?.into_iter().collect();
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
    conn.commit()?;
    Ok(())
}

/// Holds the receipt door's probe to what its steps do, at every open a test
/// makes.
#[cfg(test)]
mod check {
    use hylla_sqlite::upgrade::Probe;
    use hylla_storage::BoardFormat;
    use rusqlite::Connection;

    use super::{receipt_probe, receipt_steps};
    use crate::SqliteError;
    use crate::window::Layout;

    /// What the probe and the steps said of the file before the door ran.
    pub(super) struct Before {
        due: bool,
        would_write: bool,
    }

    /// Runs the receipt steps with every write refused, and reads the probe.
    /// A failure that is not a refused write fails the open here, so the
    /// check never turns itself off.
    pub(super) fn before_receipt_steps(
        conn: &mut Connection,
        layout: Layout,
        format: BoardFormat,
    ) -> Result<Before, SqliteError> {
        let due = receipt_probe(conn, format)? != Probe::Current;
        conn.pragma_update(None, "query_only", true)?;
        let ran = hylla_sqlite::upgrade::guarded(
            &mut *conn,
            |_| Ok(Probe::Due(())),
            |conn, (), leave| receipt_steps(conn, layout, format, leave),
        );
        conn.pragma_update(None, "query_only", false)?;
        let would_write = match ran {
            Ok(()) => false,
            Err(SqliteError::Backend(error))
                if error
                    .code()
                    .is_some_and(|code| code.primary == rusqlite::ffi::SQLITE_READONLY) =>
            {
                true
            }
            Err(other) => return Err(other),
        };
        Ok(Before { due, would_write })
    }

    /// The probe answers due exactly when a step would write, and current
    /// once the door ran.
    pub(super) fn after_receipt_steps(
        conn: &Connection,
        format: BoardFormat,
        before: Before,
    ) -> Result<(), SqliteError> {
        assert_eq!(
            before.due, before.would_write,
            "{format:?}: the receipt probe found a step due: {}; a step would write: {}",
            before.due, before.would_write
        );
        assert_eq!(
            receipt_probe(conn, format)?,
            Probe::Current,
            "{format:?}: the receipt door left a step due"
        );
        Ok(())
    }
}

/// Holds the schema probe to what the steps do, at every open a test makes.
#[cfg(test)]
impl SqliteStorage {
    /// Runs the schema steps with every write refused and says whether one
    /// tried to write, or the steps' own error when one failed for another
    /// reason.
    fn steps_would_write(
        &self,
        conn: &mut Connection,
    ) -> Result<Result<bool, SqliteError>, SqliteError> {
        conn.pragma_update(None, "query_only", true)?;
        let ran = hylla_sqlite::upgrade::guarded(
            &mut *conn,
            |_| Ok(Probe::Due(())),
            |conn, (), leave| self.schema_steps(conn, leave).map(drop),
        );
        conn.pragma_update(None, "query_only", false)?;
        Ok(match ran {
            Ok(()) => Ok(false),
            Err(SqliteError::Backend(error))
                if error
                    .code()
                    .is_some_and(|code| code.primary == rusqlite::ffi::SQLITE_READONLY) =>
            {
                Ok(true)
            }
            Err(error) => Err(error),
        })
    }

    /// The probe answers due exactly when a step would write, and current
    /// once the steps ran. Steps that fail for another reason must fail the
    /// open too, so an open that passed after them is a probe fault.
    fn check_schema_probe(
        &self,
        conn: &Connection,
        steps_would_write: Result<bool, SqliteError>,
        stepped: bool,
    ) -> Result<(), SqliteError> {
        let would_write = steps_would_write.unwrap_or_else(|error| {
            panic!("the open passed, yet the schema steps fail with every write refused: {error}")
        });
        assert_eq!(
            stepped, would_write,
            "the schema probe ran the steps: {stepped}; a step would write: {would_write}"
        );
        if stepped {
            assert_eq!(
                self.schema_probe(conn)?.0,
                Probe::Current,
                "the steps left a step due"
            );
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use hylla_test_support::rows::{NodeRow, ScopeKey, Window, open_sql};

    use super::*;

    /// The snapshot-dating triggers as they were written before their closed
    /// test came from the window home.
    fn snapshot_trigger_sql_as_written(table: &str) -> String {
        let undated = |end: &str| {
            format!(
                "(NEW.{end} IS NOT NULL AND NOT EXISTS (
                 SELECT 1 FROM snapshots
                 WHERE scope_kind = NEW.scope_kind AND artifact_id = NEW.artifact_id
                   AND branch = NEW.branch AND snapshot = NEW.{end}))"
            )
        };
        let record = |end: &str| {
            format!(
                "INSERT INTO snapshots (scope_kind, artifact_id, branch, snapshot, created_at)
                 SELECT NEW.scope_kind, NEW.artifact_id, NEW.branch, NEW.{end}, {now}
                 WHERE {undated};",
                now = hylla_sqlite::utc::SQL_NOW,
                undated = undated(end),
            )
        };
        let when = format!(
            "{} OR {}",
            undated("snapshot_start"),
            undated("snapshot_end")
        );
        let body = format!("{}\n{}", record("snapshot_start"), record("snapshot_end"));
        format!(
            "CREATE TRIGGER IF NOT EXISTS {table}_snapshot_ai AFTER INSERT ON {table}
    WHEN {when} BEGIN
{body}
END;
CREATE TRIGGER IF NOT EXISTS {table}_snapshot_au
    AFTER UPDATE OF snapshot_start, snapshot_end ON {table}
    WHEN {when} BEGIN
{body}
END;"
        )
    }

    /// The dating triggers and the backfill take the closed test from the
    /// window home and keep their text, so an existing file sees no changed
    /// trigger.
    #[test]
    fn the_snapshot_dating_text_is_unchanged() {
        let layout = crate::window::Layout::NullOpen;
        for table in WINDOWED_TABLES {
            assert_eq!(
                snapshot_trigger_sql(layout, table),
                snapshot_trigger_sql_as_written(table),
                "{table}"
            );
            assert_eq!(
                backfill_snapshot_times_sql(layout, table),
                format!(
                    "INSERT INTO snapshots
                     (scope_kind, artifact_id, branch, snapshot, created_at, backfilled)
                 SELECT scope_kind, artifact_id, branch, snapshot, ?1, 1 FROM (
                     SELECT scope_kind, artifact_id, branch, snapshot_start AS snapshot
                         FROM {table}
                     UNION
                     SELECT scope_kind, artifact_id, branch, snapshot_end
                         FROM {table} WHERE snapshot_end IS NOT NULL
                 ) AS named
                 WHERE NOT EXISTS (
                     SELECT 1 FROM snapshots AS s
                     WHERE s.scope_kind = named.scope_kind AND s.artifact_id = named.artifact_id
                       AND s.branch = named.branch AND s.snapshot = named.snapshot)"
                ),
                "{table}"
            );
        }
    }

    /// Each full index's columns in order. Unnamed expression keys stay `None`,
    /// so the prefix check conservatively flags potentially repeated expressions.
    async fn full_indexes(
        storage: &SqliteStorage,
        table: &str,
    ) -> Vec<(String, Vec<Option<String>>)> {
        let mut names = storage
            .conn
            .query(
                "SELECT name FROM pragma_index_list(?1) WHERE partial = 0 ORDER BY name",
                [table],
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
            let indexes = full_indexes(&storage, table).await;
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
    async fn ensure_schema_is_idempotent() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
                        format!("CREATE INDEX {index}\n    ON {table} (scope_kind, artifact_id, branch, COALESCE(snapshot_end, snapshot_start))")
                    );
                }
                Ok(())
            })
            .await
            .expect("high-water expression indexes");
    }

    #[tokio::test]
    async fn ensure_schema_adds_high_water_indexes_to_an_existing_database() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path).await.expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch(
                "DROP INDEX idx_nodes_high_water;
                 DROP INDEX idx_edges_high_water;",
            )
            .await
            .expect("database without high-water indexes");
        storage
            .conn
            .with_conn_once(|conn| {
                NodeRow::new(
                    ScopeKey::artifact("history", "main"),
                    "n",
                    Window::closed(1, 7),
                )
                .kind("code.Function")
                .name("n")
                .insert(conn)?;
                Ok(())
            })
            .await
            .expect("database without high-water indexes");
        drop(storage);

        let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
        reopened.ensure_schema().await.expect("upgrade");
        assert_high_water_indexes(&reopened).await;
        reopened
            .conn
            .with_read(|conn| {
                assert_eq!(
                    crate::reads::scope_high_water(
                        conn,
                        "artifact",
                        "history",
                        "main",
                        hylla_storage::BoardFormat::Legacy,
                        None
                    )?,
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
        let layout = storage.layout();
        storage
            .conn
            .with_read(move |conn| {
                let ddl: String = conn.query_row(
                    "SELECT sql FROM sqlite_master
                     WHERE type = 'index' AND name = 'idx_nodes_open' AND tbl_name = 'nodes'",
                    (),
                    |row| row.get(0),
                )?;
                assert_eq!(
                    ddl,
                    "CREATE INDEX idx_nodes_open\n    ON nodes (scope_kind, artifact_id, branch, node_id) WHERE snapshot_end IS NULL"
                );
                let get_node = crate::reads::get_node_sql(layout);
                for (name, sql) in [
                    ("open_cas_row", crate::apply::OPEN_CAS_ROW_SQL.get(layout)),
                    ("graft_open_carryforward", crate::apply::GRAFT_CARRYFORWARD_SQL.get(layout)),
                    ("close_open_node_window", crate::apply::OPEN_NODE_WINDOW_SQL.get(layout)),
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

    /// A file holding the open-edge index keyed on the whole edge identity
    /// gains this build's target-only definition on open and keeps its edges.
    /// The rewrite runs once: a second open changes no schema.
    #[tokio::test]
    async fn ensure_schema_narrows_the_open_edge_index_of_an_existing_database() {
        let layout = crate::window::Layout::NullOpen;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path).await.expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch(
                "DROP INDEX idx_edges_open_by_to;
                 CREATE INDEX idx_edges_open_by_to
                     ON edges (scope_kind, artifact_id, branch, to_id, from_id, edge_family, relation_kind)
                     WHERE snapshot_end IS NULL;
                 INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                     relation_kind, algo_provenance, confidence, confidence_tier, snapshot_start)
                 VALUES ('artifact', 'history', 'main', 'a', 'b', 'depends_on', 'calls', 'test',
                     1, 'EXTRACTED', 1);",
            )
            .await
            .expect("a file with the full-identity index");
        drop(storage);

        let stored = |storage: SqliteStorage| async move {
            storage
                .conn
                .with_read(|conn| {
                    let sql: String = conn.query_row(
                        "SELECT sql FROM sqlite_master WHERE type = 'index' AND name = ?1",
                        [OPEN_EDGE_INTO_INDEX],
                        |row| row.get(0),
                    )?;
                    let edges: i64 =
                        conn.query_row("SELECT count(*) FROM edges", (), |row| row.get(0))?;
                    let schema_version: i64 =
                        conn.query_row("PRAGMA schema_version", (), |row| row.get(0))?;
                    Ok((sql, edges, schema_version))
                })
                .await
                .expect("the index, the edges and the schema version")
        };
        let mut versions = Vec::new();
        for open in ["upgrade", "idempotent reopen"] {
            let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
            reopened.ensure_schema().await.expect(open);
            let (sql, edges, schema_version) = stored(reopened).await;
            assert_eq!(
                (sql, edges),
                (OPEN_EDGE_INTO_INDEX_SQL.get(layout).to_owned(), 1),
                "{open}"
            );
            versions.push(schema_version);
        }
        assert_eq!(
            versions[0], versions[1],
            "the second open rewrote the schema"
        );
    }

    /// A file written before the open-window index gains it on open, and the
    /// reads it serves still answer the one open row of a long history.
    #[tokio::test]
    async fn ensure_schema_adds_the_open_node_index_to_an_existing_database() {
        let layout = crate::window::Layout::NullOpen;
        const CLOSED: i64 = 40;
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&path).await.expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .conn
            .execute_batch("DROP INDEX idx_nodes_open;")
            .await
            .expect("a database without the open-window index");
        storage
            .conn
            .with_conn_once(|conn| {
                let history = ScopeKey::artifact("history", "main");
                for start in 1..=CLOSED {
                    NodeRow::new(history, "n", Window::closed(start, start + 1))
                        .kind("work.column")
                        .name("n")
                        .insert(conn)?;
                }
                NodeRow::new(history, "n", Window::open(CLOSED + 1))
                    .kind("work.column")
                    .name("n")
                    .insert(conn)?;
                Ok(())
            })
            .await
            .expect("a database without the open-window index");
        drop(storage);

        let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
        reopened.ensure_schema().await.expect("upgrade");
        assert_open_node_index(&reopened).await;
        reopened
            .conn
            .with_read(move |conn| {
                let mut statement = conn.prepare(crate::apply::OPEN_NODE_WINDOW_SQL.get(layout))?;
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
    async fn receipt_projection_schema_invalidates_on_graph_mutation() {
        let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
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
                "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                 VALUES ('artifact','hylla.work','main','hylla.work@main/receipt/r','work.receipt','r',1000000,'{}');"
            )?;
            let state: (i64, Option<i64>) = conn.query_row(
                "SELECT generation,validated_generation FROM work_receipt_projection_state WHERE artifact_id='hylla.work' AND branch='main'",
                [], |row| Ok((row.get(0)?, row.get(1)?)),
            )?;
            assert_eq!(state, (1, None));
            conn.execute("UPDATE work_receipt_projection_state SET validated_generation=generation", [])?;
            for index in 0..32 {
                conn.execute("INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content) VALUES ('artifact','hylla.work','main',?,'work.comment','comment',1000000,'{}')", [format!("ordinary-{index}")])?;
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
                ("INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,snapshot_start) VALUES ('artifact','hylla.work','main','hylla.work@main/receipt/r','hylla.work@main/card/c','depends_on','receipt_of','fixture',1,'extracted',1000000)", 3),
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
        let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        storage.conn.with_conn(|conn| {
            conn.execute_batch("INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content) VALUES('artifact','hylla.work','main','item','work.receipt','item',1000000,'{}');")?;
            for (sql,branches) in [
                ("UPDATE nodes SET kind='work.comment' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET kind='work.receipt' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET kind='work.question' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET kind='work.answer' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET content='answer changed' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET kind='work.card' WHERE node_id='item'",vec!["main"]),
                ("UPDATE nodes SET branch='other' WHERE node_id='item'",vec!["main","other"]),
                ("DELETE FROM nodes WHERE node_id='item'",vec!["other"]),
            ] {
                conn.execute("DELETE FROM work_addressed_projection_state",[])?;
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
        let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        storage.conn.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                 VALUES ('artifact','hylla.work','main','source','work.comment','source',1000000,'{}');
                 INSERT INTO edges (scope_kind,artifact_id,branch,from_id,to_id,edge_family,relation_kind,algo_provenance,confidence,confidence_tier,snapshot_start)
                 VALUES ('artifact','hylla.work','main','source','target','depends_on','on','fixture',1,'extracted',1000000);"
            )?;
            for (sql, branches) in [
                ("UPDATE nodes SET kind='work.receipt' WHERE node_id='source'", vec!["main"]),
                ("UPDATE nodes SET kind='work.comment' WHERE node_id='source'", vec!["main"]),
                ("UPDATE edges SET relation_kind='receipt_of'", vec!["main"]),
                ("UPDATE nodes SET content='changed' WHERE node_id='source'", vec!["main"]),
                ("UPDATE nodes SET branch='other' WHERE node_id='source'", vec!["main", "other"]),
                ("UPDATE nodes SET branch='main' WHERE node_id='source'", vec!["main", "other"]),
                ("UPDATE edges SET branch='other'", vec!["main", "other"]),
                ("UPDATE edges SET relation_kind='on'", vec!["other"]),
                ("UPDATE edges SET branch='main', relation_kind='receipt_of'", vec!["main", "other"]),
                ("DELETE FROM nodes WHERE node_id='source'", vec!["main"]),
                ("INSERT INTO nodes (scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content) VALUES ('artifact','hylla.work','main','source','work.comment','source',1000000,'{}')", vec!["main"]),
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
        let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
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

    /// The update triggers whose definitions carry a column list.
    const LISTED_UPDATE_TRIGGERS: [&str; 3] = [
        "nodes_fts_au",
        "work_addressed_nodes_UPDATE",
        "work_receipt_nodes_UPDATE",
    ];

    /// `sql` as a build before column lists wrote it: the same text, firing on
    /// every column.
    fn without_column_list(sql: &str) -> String {
        let start = sql
            .find(" AFTER UPDATE OF ")
            .unwrap_or_else(|| panic!("stored trigger names no columns: {sql}"))
            + " AFTER UPDATE".len();
        let end = start + sql[start..].find(" ON ").expect("ON clause");
        format!("{}{}", &sql[..start], &sql[end..])
    }

    fn stored_triggers(conn: &Connection) -> Result<Vec<(String, String)>, SqliteError> {
        let mut statement =
            conn.prepare("SELECT name, sql FROM sqlite_master WHERE type='trigger' ORDER BY name")?;
        let rows = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    }

    /// A work file opened the way the board opens it.
    async fn open_work_file(path: &std::path::Path) -> SqliteStorage {
        let storage = SqliteStorage::open_local_as(path, crate::StoreRole::Work)
            .await
            .expect("open");
        storage.use_write_ahead_log().await.expect("wal");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        storage
    }

    /// A file an older build wrote carries the update triggers with no column
    /// list. An open swaps in the listed ones, and the next open finds nothing to
    /// change and commits nothing.
    #[tokio::test]
    async fn an_open_replaces_unlisted_update_triggers_once_then_writes_nothing() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        let fresh = open_work_file(&path).await;
        let wanted = fresh
            .conn
            .with_read(|conn| stored_triggers(conn))
            .await
            .expect("fresh triggers");
        fresh
            .conn
            .with_conn(|conn| {
                for (name, sql) in stored_triggers(conn)? {
                    if LISTED_UPDATE_TRIGGERS.contains(&name.as_str()) {
                        let old = without_column_list(&sql);
                        conn.execute_batch(&format!("DROP TRIGGER {name}; {old};"))?;
                    }
                }
                conn.execute_batch(
                    "INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation,validated_generation) VALUES('artifact','hylla.work','main',7,7);
                     INSERT INTO work_receipt_projection_state(scope_kind,artifact_id,branch,generation,validated_generation) VALUES('artifact','hylla.work','main',7,7);",
                )?;
                Ok(())
            })
            .await
            .expect("write the old definitions");
        drop(fresh);
        let old = rusqlite::Connection::open(&path).expect("observer");
        let stored = stored_triggers(&old).expect("old triggers");
        assert_ne!(stored, wanted, "setup: the file holds the old definitions");
        for name in LISTED_UPDATE_TRIGGERS {
            let sql = &stored.iter().find(|(n, _)| n == name).expect(name).1;
            assert!(!sql.contains(" OF "), "setup: {name} is unlisted: {sql}");
        }

        let data_version = |conn: &rusqlite::Connection| -> i64 {
            conn.query_row("PRAGMA data_version", [], |row| row.get(0))
                .expect("data_version")
        };
        let before = data_version(&old);
        let upgraded = open_work_file(&path).await;
        assert_ne!(data_version(&old), before, "the upgrade commits");
        assert_eq!(stored_triggers(&old).expect("upgraded"), wanted);
        let validated = |table: &str| -> Option<i64> {
            old.query_row(
                &format!("SELECT validated_generation FROM {table} WHERE branch='main'"),
                [],
                |row| row.get(0),
            )
            .expect("state")
        };
        assert_eq!(
            validated("work_addressed_projection_state"),
            None,
            "a replaced trigger set requires revalidation"
        );
        assert_eq!(validated("work_receipt_projection_state"), None);
        drop(upgraded);

        let settled = data_version(&old);
        let again = open_work_file(&path).await;
        again.ensure_search_schema().await.expect("search schema");
        again
            .ensure_work_receipt_schema()
            .await
            .expect("work schema again");
        assert_eq!(
            data_version(&old),
            settled,
            "an up-to-date file must commit nothing at open"
        );
        assert_eq!(stored_triggers(&old).expect("unchanged"), wanted);
    }

    /// The projection triggers skip every column no projection reads, so a
    /// stored vector or an enrichment flag keeps routing valid.
    #[tokio::test]
    async fn flag_updates_keep_both_projections_valid() {
        let storage = SqliteStorage::open_in_memory_as(crate::StoreRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        storage
            .ensure_work_receipt_schema()
            .await
            .expect("work schema");
        storage.conn.with_conn(|conn| {
            conn.execute_batch(
                "INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                 VALUES('artifact','hylla.work','main','card','work.card','card',1000000,'{\"to\":[\"orch\"],\"body\":\"qzvflagbody\"}');
                 INSERT INTO nodes(scope_kind,artifact_id,branch,node_id,kind,name,snapshot_start,content)
                 VALUES('artifact','hylla.work','main','receipt','work.receipt','receipt',1000000,'{}');
                 INSERT INTO work_addressed_projection_state(scope_kind,artifact_id,branch,generation,validated_generation) VALUES('artifact','hylla.work','main',5,5)
                 ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET generation=5,validated_generation=5;
                 INSERT INTO work_receipt_projection_state(scope_kind,artifact_id,branch,generation,validated_generation) VALUES('artifact','hylla.work','main',5,5)
                 ON CONFLICT(scope_kind,artifact_id,branch) DO UPDATE SET generation=5,validated_generation=5;",
            )?;
            let states = |conn: &Connection| -> Result<Vec<(i64, Option<i64>)>, SqliteError> {
                let mut out = Vec::new();
                for table in ["work_addressed_projection_state", "work_receipt_projection_state"] {
                    out.push(conn.query_row(
                        &format!("SELECT generation,validated_generation FROM {table} WHERE branch='main'"),
                        [],
                        |row| Ok((row.get(0)?, row.get(1)?)),
                    )?);
                }
                Ok(out)
            };
            let index = |conn: &Connection| -> Result<String, SqliteError> {
                Ok(conn.query_row(
                    "SELECT COALESCE(group_concat(id || ':' || hex(block), ','), '') FROM (SELECT id, block FROM nodes_fts_data ORDER BY id)",
                    [],
                    |row| row.get(0),
                )?)
            };
            let ready = vec![(5, Some(5)), (5, Some(5))];
            assert_eq!(states(conn)?, ready, "setup: both projections valid");
            let indexed = index(conn)?;
            for node in ["card", "receipt"] {
                for set in [
                    "embedding_rejected = 1",
                    "embedding_rejected = 0",
                    "enrichment_json = '{}', enrichment_status = 'fixture'",
                    "review_due = 1, review_pass = 1",
                    "veracity = 0.5",
                    "external_calls_json = '[]', split_label_json = '{}', structural_only = 1",
                    "file_path = 'f', locator_json = '{}'",
                ] {
                    let sql = format!("UPDATE nodes SET {set} WHERE node_id = '{node}'");
                    conn.execute(&sql, [])?;
                    assert_eq!(states(conn)?, ready, "{sql}");
                    assert_eq!(index(conn)?, indexed, "{sql} rewrote the keyword index");
                }
            }
            // Controls: a routed column still invalidates each projection.
            conn.execute("UPDATE nodes SET content = '{\"to\":[\"planner\"]}' WHERE node_id = 'card'", [])?;
            assert_eq!(states(conn)?, vec![(6, None), (5, Some(5))], "recipient change");
            conn.execute("UPDATE nodes SET snapshot_end = 2000000 WHERE node_id = 'receipt'", [])?;
            assert_eq!(states(conn)?, vec![(6, None), (6, None)], "receipt close");
            conn.execute("UPDATE work_addressed_projection_state SET validated_generation = generation", [])?;
            conn.execute("UPDATE nodes SET snapshot_end = 2000000 WHERE node_id = 'card'", [])?;
            assert_eq!(states(conn)?, vec![(7, None), (6, None)], "item close");
            Ok(())
        }).await.expect("flag updates");
    }

    #[tokio::test]
    async fn corpus_schema_does_not_create_receipt_projection() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
    fn naming_checkpoint_columns(sql: &str) -> String {
        const POSITIONAL: &str = "INSERT INTO ingest_checkpoints VALUES";
        assert!(sql.starts_with(POSITIONAL), "{sql}");
        sql.replacen(
            POSITIONAL,
            "INSERT INTO ingest_checkpoints (
                artifact_id, branch, candidate_snapshot, base_snapshot,
                publication_mapping_present, publication_mapping_snapshot,
                publication_mapping_version, publication_mapping_scheme,
                publication_mapping_label, publication_mapping_git_hash,
                request_digest, write_digest, state, payload_version, receipt_seed,
                nodes_written, edges_written, windows_closed, files_evicted,
                embeddings_written, embeddings_rejected_over_cap, result_receipt
            ) VALUES",
            1,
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
            ("h2", "1, 2000000, NULL, 'semver_decimal', NULL, NULL"),
            // Present mapping carrying no snapshot at all.
            ("h3", "1, NULL, NULL, NULL, NULL, NULL"),
            ("h4", "1, NULL, 7, 'git_ordinal', NULL, NULL"),
            // Already-FALSE arms: negative release, unknown scheme.
            ("h5", "1, 2000000, -1, 'semver_decimal', NULL, NULL"),
            ("h6", "1, 2000000, 42, 'bogus', NULL, NULL"),
            // The bit-packed token is no scheme of this version.
            ("h7", "1, 2000000, 42, 'semver_bitpack', NULL, NULL"),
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
            ("k2", "1, 2000000, 0, 'semver_decimal', NULL, NULL"),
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
    /// re-upserts at the same `snapshot_start`).
    #[tokio::test]
    async fn ensure_schema_backfills_promoted_columns_on_upgrade() {
        use hylla_model::{Enrichment, EnrichmentStatus};

        let storage = SqliteStorage::open_in_memory().await.expect("open");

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
                    snapshot_start INTEGER NOT NULL,
                    snapshot_end INTEGER,
                    enrichment_json TEXT,
                    content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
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
                     snapshot_start, enrichment_json)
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

    /// A fill that fails after its columns were added leaves no column
    /// behind: the next open adds the columns again and fills them. The
    /// look sees only whether the columns exist, so columns that outlived
    /// their fill would stay empty for good.
    #[tokio::test]
    async fn a_failed_fill_leaves_no_enrichment_column_behind() {
        use hylla_model::{Enrichment, EnrichmentStatus};

        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
                    snapshot_start INTEGER NOT NULL,
                    snapshot_end INTEGER,
                    enrichment_json TEXT,
                    content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
                );
                "#,
            )
            .await
            .expect("seed pre-upgrade nodes table");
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
                     snapshot_start, enrichment_json)
                 VALUES ('CORPUS', 'a', 'main', 'n1', 'code.Function', 'f',
                     1, ?1)",
                [blob],
            )
            .await
            .expect("insert blob-enriched row");

        // The fill fails between the added columns and their values, as a
        // crash there would stop it.
        storage
            .conn
            .execute_batch(
                "CREATE TRIGGER fail_the_fill BEFORE UPDATE ON nodes
                 BEGIN SELECT RAISE(ABORT, 'the fill stops'); END;",
            )
            .await
            .expect("seed the failing fill");
        storage
            .ensure_schema()
            .await
            .expect_err("the open whose fill fails fails");
        let mut rows = storage
            .conn
            .query(
                "SELECT count(*) FROM pragma_table_info('nodes')
                 WHERE name IN ('enrichment_status', 'review_due', 'review_pass')",
                (),
            )
            .await
            .expect("column query");
        let left = rows.next().await.expect("row fetch").expect("count row");
        assert_eq!(
            left.get::<i64>(0).expect("count"),
            0,
            "a failed fill must take its added columns back"
        );
        drop(rows);

        storage
            .conn
            .execute_batch("DROP TRIGGER fail_the_fill;")
            .await
            .expect("drop the failing fill");
        storage.ensure_schema().await.expect("the next open");
        let mut rows = storage
            .conn
            .query(
                "SELECT enrichment_status, review_due, review_pass FROM nodes
                 WHERE node_id = 'n1'",
                (),
            )
            .await
            .expect("filled query");
        let row = rows.next().await.expect("row fetch").expect("the row");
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

        let storage = SqliteStorage::open_in_memory().await.expect("open");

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
                    snapshot_start INTEGER NOT NULL, snapshot_end INTEGER,
                    enrichment_json TEXT, content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
                );
                CREATE TABLE edges (
                    scope_kind TEXT NOT NULL, artifact_id TEXT NOT NULL, branch TEXT NOT NULL,
                    from_id TEXT NOT NULL, to_id TEXT NOT NULL, edge_family TEXT NOT NULL,
                    relation_kind TEXT NOT NULL DEFAULT '', algo_provenance TEXT NOT NULL,
                    confidence REAL NOT NULL, confidence_tier TEXT NOT NULL,
                    snapshot_start INTEGER NOT NULL, snapshot_end INTEGER,
                    PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, snapshot_start)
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
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start)
                 VALUES ('artifact', ?1, 'main', ?2, 'code.Function', 'f', 1)",
                ("github.com/me/foo", node_id.as_str()),
            )
            .await
            .expect("seed legacy artifact node");
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start)
                 VALUES ('corpus', '', '', ?1, 'concept.Concept', 'c', 1)",
                [corpus_id.as_str()],
            )
            .await
            .expect("seed legacy corpus node");
        storage
            .conn
            .execute(
                "INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                    relation_kind, algo_provenance, confidence, confidence_tier, snapshot_start)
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

        let storage = SqliteStorage::open_in_memory().await.expect("open");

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
                    snapshot_start INTEGER NOT NULL, snapshot_end INTEGER,
                    enrichment_json TEXT, content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
                );
                "#,
            )
            .await
            .expect("seed pre-embedding_rejected nodes table");

        // A legacy row with the adapter's real tokens (lowercase scope_kind).
        storage
            .conn
            .execute(
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start)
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

    /// A database from before the structural-only label: both
    /// tables gain the column, every legacy row reads unlabelled (each came
    /// from an ingest that embedded or refused), and the added column refuses
    /// a value no writer makes exactly as a fresh table's does.
    #[tokio::test]
    async fn ensure_schema_adds_structural_only_columns_and_legacy_rows_read_unlabelled() {
        use std::num::NonZeroU32;

        use hylla_model::{ArtifactRef, NodeIdBuilder, NodeQuery, Scope};

        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
                    snapshot_start INTEGER NOT NULL, snapshot_end INTEGER,
                    enrichment_json TEXT, content TEXT,
                    PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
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
                "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, snapshot_start)
                 VALUES ('artifact', ?1, 'main', ?2, 'code.Function', 'f', 1000000)",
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

    /// `edges` and its indexes exactly as a database created before the span
    /// columns carried them.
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
            snapshot_start INTEGER NOT NULL,
            snapshot_end INTEGER,
            PRIMARY KEY (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind, snapshot_start)
        );
        CREATE INDEX idx_edges_identity
            ON edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family, relation_kind);
        CREATE INDEX idx_edges_open_by_to
            ON edges (scope_kind, artifact_id, branch, to_id)
            WHERE snapshot_end IS NULL;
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
                    relation_kind, algo_provenance, confidence, confidence_tier, snapshot_start)
                 VALUES ('artifact', ?1, 'main', ?2, ?3, 'depends_on', 'imports', 'ts@0.1.0', 0.9, 'EXTRACTED', 1)",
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
    /// `snapshot_start` so no key collides.
    async fn insert_partial_span(
        storage: &SqliteStorage,
        edge: &LegacyEdge,
    ) -> Result<(), SqliteError> {
        storage
            .conn
            .execute(
                "INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                    relation_kind, algo_provenance, confidence, confidence_tier, snapshot_start,
                    span_ordinal, span_start, span_end)
                 VALUES ('artifact', ?1, 'main', ?2, ?3, 'depends_on', 'imports', 'ts@0.1.0', 0.9,
                    'EXTRACTED', 2, 0, 0, NULL)",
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
                "idx_edges_closed",
                "idx_edges_high_water",
                "idx_edges_into",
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
            detail.contains("snapshot_start=2"),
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
        let storage = SqliteStorage::open_in_memory().await.expect("open");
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
            let storage = SqliteStorage::open_local(&path).await.expect("open");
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

        let storage = SqliteStorage::open_local(&path).await.expect("reopen");
        storage.ensure_schema().await.expect("next open completes");
        assert!(
            edges_table_sql(&storage)
                .await
                .contains(EDGE_SPAN_CHECK_SQL)
        );
        assert_eq!(hydrated_edges(&storage, &edge).await.len(), 1);
        assert!(insert_partial_span(&storage, &edge).await.is_err());
    }

    /// The `nodes` shape every database had before node rows carried a uuid.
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
            snapshot_start INTEGER NOT NULL,
            snapshot_end INTEGER,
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
            PRIMARY KEY (scope_kind, artifact_id, branch, node_id, snapshot_start)
        );
        CREATE INDEX idx_nodes_open_by_file
            ON nodes (scope_kind, artifact_id, branch, file_path)
            WHERE snapshot_end IS NULL;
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
                     snapshot_start, snapshot_end, content)
                 VALUES ('artifact', 'github.com/me/foo', 'main', ?1, 'code.Function', ?1,
                     ?2, ?3, ?4)",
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
                    relation_kind, algo_provenance, confidence, confidence_tier, snapshot_start)
                 VALUES ('artifact', 'github.com/me/foo', 'main', 'github.com/me/foo@main/a',
                    'github.com/me/foo@main/b', 'depends_on', 'calls', 'lsp@0.1.0', 0.9,
                    'EXTRACTED', 2000000)",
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
        let storage = SqliteStorage::open_local(&path).await.expect("open");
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
        let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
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
            let storage = SqliteStorage::open_local(&path).await.expect("open");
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
        let storage = SqliteStorage::open_local(&path).await.expect("reopen");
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

        let storage = SqliteStorage::open_local(&path).await.expect("open");
        let err = storage
            .ensure_schema()
            .await
            .expect_err("a newer file is refused");
        assert!(
            matches!(err, SqliteError::SchemaTooNew { found, supported }
                if found == newer && supported == CORPUS_SCHEMA_VERSION),
            "{err:?}"
        );
        assert!(matches!(
            storage.schema_version().await,
            Err(SqliteError::SchemaTooNew { .. })
        ));
        assert_eq!(
            scalar(&storage, "SELECT count(*) FROM sqlite_master").await,
            0,
            "nothing created"
        );
        assert_eq!(
            scalar(&storage, "PRAGMA user_version").await,
            newer,
            "stamp left as found"
        );
    }

    /// Each stamp read in each role: the format it opens as, or the refusal
    /// naming the newest stamp the role reads.
    #[test]
    fn each_stamp_opens_as_its_format_or_is_refused() {
        use crate::StoreRole::{Corpus, Work};
        let too_new = |found, supported| Err((found, supported));
        type Opens = Result<BoardFormat, (i64, i64)>;
        let cases: [(&str, i64, crate::StoreRole, Opens); 10] = [
            ("fresh board", 0, Work, Ok(BoardFormat::Legacy)),
            (
                "legacy board",
                CORPUS_SCHEMA_VERSION,
                Work,
                Ok(BoardFormat::Legacy),
            ),
            (
                "compact board",
                WORK_FORMAT_COMPACT,
                Work,
                Ok(BoardFormat::Compact),
            ),
            ("lean board", WORK_FORMAT_LEAN, Work, Ok(BoardFormat::Lean)),
            (
                "past the corpus",
                CORPUS_SCHEMA_VERSION + 1,
                Work,
                too_new(CORPUS_SCHEMA_VERSION + 1, WORK_FORMAT_LEAN),
            ),
            (
                "past lean",
                WORK_FORMAT_LEAN + 1,
                Work,
                too_new(WORK_FORMAT_LEAN + 1, WORK_FORMAT_LEAN),
            ),
            (
                "corpus",
                CORPUS_SCHEMA_VERSION,
                Corpus,
                Ok(BoardFormat::Legacy),
            ),
            (
                "compact as corpus",
                WORK_FORMAT_COMPACT,
                Corpus,
                too_new(WORK_FORMAT_COMPACT, CORPUS_SCHEMA_VERSION),
            ),
            (
                "lean as corpus",
                WORK_FORMAT_LEAN,
                Corpus,
                too_new(WORK_FORMAT_LEAN, CORPUS_SCHEMA_VERSION),
            ),
            (
                "past lean as corpus",
                WORK_FORMAT_LEAN + 1,
                Corpus,
                too_new(WORK_FORMAT_LEAN + 1, CORPUS_SCHEMA_VERSION),
            ),
        ];
        for (name, found, role, want) in cases {
            let got = match format_of_stamp(found, role) {
                Ok(format) => Ok(format),
                Err(SqliteError::SchemaTooNew { found, supported }) => Err((found, supported)),
                Err(other) => panic!("{name}: {other:?}"),
            };
            assert_eq!(got, want, "{name}");
        }
    }

    /// The layout is read from the file's stamp, by the schema open and by a
    /// second handle's stamp read alike. Every stamp this build reads keeps
    /// an open end as NULL.
    #[tokio::test]
    async fn layout_follows_the_stamp() {
        use crate::window::Layout;
        let cases = [
            ("corpus file", crate::StoreRole::Corpus, BoardFormat::Legacy),
            ("Legacy board", crate::StoreRole::Work, BoardFormat::Legacy),
            (
                "Compact board",
                crate::StoreRole::Work,
                BoardFormat::Compact,
            ),
            ("Lean board", crate::StoreRole::Work, BoardFormat::Lean),
        ];
        for (name, role, format) in cases {
            let dir = tempfile::tempdir().expect("dir");
            let path = dir.path().join("store.db");
            hylla_test_support::board_format::prepare_board_file(&path, format).expect("file");
            let opened = SqliteStorage::open_local_as(&path, role)
                .await
                .expect("open");
            opened.ensure_schema().await.expect("schema");
            assert_eq!(opened.board_format(), Some(format), "{name}");
            assert_eq!(opened.layout(), Layout::NullOpen, "{name}: schema open");
            drop(opened);
            let second = SqliteStorage::open_local_as(&path, role)
                .await
                .expect("second open");
            assert_eq!(
                second.load_board_format().await.expect("stamp"),
                format,
                "{name}"
            );
            assert_eq!(second.layout(), Layout::NullOpen, "{name}: stamp read");
        }
    }

    /// The stamp step never lowers a board format's stamp: a Compact or Lean
    /// file keeps its stamp and gets no table.
    #[test]
    fn the_stamp_step_keeps_each_board_format_stamp() {
        let layout = crate::window::Layout::NullOpen;
        for stamp in [WORK_FORMAT_COMPACT, WORK_FORMAT_LEAN] {
            let mut conn = rusqlite::Connection::open_in_memory().expect("conn");
            conn.pragma_update(None, "user_version", stamp)
                .expect("stamp");
            stamp_schema_version(&mut conn, layout, crate::StoreRole::Work).expect("stamp step");
            let after: i64 = conn
                .query_row("PRAGMA user_version", [], |row| row.get(0))
                .expect("read");
            let objects: i64 = conn
                .query_row("SELECT count(*) FROM sqlite_master", [], |row| row.get(0))
                .expect("count");
            assert_eq!((after, objects), (stamp, 0), "{stamp}");
        }
    }

    /// A fresh file is stamped at the current version on its first open.
    #[tokio::test]
    async fn a_fresh_file_is_stamped_at_the_current_version() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );
    }

    /// The open's own test check runs the steps with every write refused. A
    /// step that fails for another reason is reported, never read as a
    /// check with nothing to say.
    #[tokio::test]
    async fn the_write_check_reports_a_step_that_fails_for_another_reason() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let first = SqliteStorage::open_local(&path).await.expect("open");
        first
            .configure_embedding_dim(std::num::NonZeroU32::new(4).expect("dim"))
            .expect("configure");
        first.ensure_schema().await.expect("first open");
        let store = SqliteStorage::open_local(&path).await.expect("open");
        store
            .configure_embedding_dim(std::num::NonZeroU32::new(8).expect("dim"))
            .expect("configure");
        let checking = store.clone();
        let would = store
            .conn
            .with_conn(move |conn| checking.steps_would_write(conn))
            .await
            .expect("the check ran");
        assert!(
            matches!(
                would,
                Err(SqliteError::VectorDimMismatch {
                    existing: 4,
                    configured: 8
                })
            ),
            "{would:?}"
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

        let storage = SqliteStorage::open_local(&path).await.expect("open");
        storage
            .configure_embedding_dim(std::num::NonZeroU32::new(8).expect("dim"))
            .expect("configure");
        storage.ensure_schema().await.expect("upgrade");
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );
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

        let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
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

        let storage = SqliteStorage::open_local(&path).await.expect("open");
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

        let storage = SqliteStorage::open_local(&path).await.expect("reopen");
        storage.ensure_schema().await.expect("next open completes");
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );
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

        let storage = SqliteStorage::open_local(&path).await.expect("open");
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

    /// The bit-packed number `major << 42 | minor << 21 | patch` an older
    /// build stored for a semver release.
    fn bitpack(major: i64, minor: i64, patch: i64) -> i64 {
        (major << 42) | (minor << 21) | patch
    }

    /// One `snapshot_versions` row a version 2 file holds: branch, snapshot,
    /// stored number and scheme token.
    type SeedMapping = (&'static str, i64, i64, &'static str);

    /// A file as version 2 left its two semver tables: `ingest_checkpoints`
    /// under the CHECK that names `semver_bitpack`, `mappings` in
    /// `snapshot_versions`, and one checkpoint of artifact
    /// `github.com/me/foo` branch `main` at candidate 4000000 whose
    /// publication mapping holds the bit-packed `checkpoint`. Stamped 2.
    fn seed_version_2_bitpack_file(
        path: &std::path::Path,
        mappings: &[SeedMapping],
        checkpoint: i64,
    ) {
        let conn = rusqlite::Connection::open(path).expect("plain open");
        conn.execute_batch(&format!(
            "CREATE TABLE snapshot_versions {};
             CREATE TABLE ingest_checkpoints {};",
            snapshot_versions_columns!(),
            ingest_checkpoints_columns!().replace("'semver_decimal'", "'semver_bitpack'"),
        ))
        .expect("version 2 tables");
        for (branch, snapshot, version, scheme) in mappings {
            conn.execute(
                "INSERT INTO snapshot_versions (artifact_id, branch, snapshot, version, scheme)
                     VALUES ('github.com/me/foo', ?1, ?2, ?3, ?4)",
                (branch, snapshot, version, scheme),
            )
            .expect("version 2 mapping");
        }
        conn.execute_batch(&naming_checkpoint_columns(&format!(
            "INSERT INTO ingest_checkpoints VALUES (
                'github.com/me/foo', 'main', 4000000, 3000000,
                1, 4000000, {checkpoint}, 'semver_bitpack', 'v1', NULL,
                'aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa',
                'bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb',
                'applied', {}, x'01', 0, 0, 0, 0, 0, 0, NULL
            )",
            hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
        )))
        .expect("version 2 checkpoint");
        conn.execute_batch("PRAGMA user_version = 2")
            .expect("stamp 2");
    }

    /// The stored SQL of `ingest_checkpoints`, its CHECK included.
    fn checkpoint_table_sql(conn: &rusqlite::Connection) -> String {
        conn.query_row(
            "SELECT sql FROM sqlite_master WHERE name = 'ingest_checkpoints'",
            (),
            |row| row.get(0),
        )
        .expect("checkpoint sql")
    }

    /// Each `(version, scheme)` of `table`, ordered by `order`.
    fn stored_semver(
        conn: &rusqlite::Connection,
        table: &str,
        version: &str,
        scheme: &str,
        order: &str,
    ) -> Vec<(i64, String)> {
        conn.prepare(&format!(
            "SELECT {version}, {scheme} FROM {table} ORDER BY {order}"
        ))
        .expect("prepare")
        .query_map((), |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("row")
    }

    /// A version 2 file's bit-packed semver numbers become the decimal number
    /// without loss, the largest bit-packed minor and patch the decimal form
    /// holds included; a git ordinal is left alone; `ingest_checkpoints` gets
    /// the CHECK that names `semver_decimal`; the file is stamped current.
    #[tokio::test]
    async fn a_version_2_file_converts_bitpacked_semver_to_the_decimal_number() {
        use hylla_model::Version;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        seed_version_2_bitpack_file(
            &path,
            &[
                ("main", 1_000_000, bitpack(1, 2, 3), "semver_bitpack"),
                (
                    "main",
                    2_000_000,
                    bitpack(9222, 999_999, 2_097_151),
                    "semver_bitpack",
                ),
                ("main", 3_000_000, 7, "git_ordinal"),
            ],
            bitpack(1, 2, 3),
        );
        let checkpoint_uuid: String = rusqlite::Connection::open(&path)
            .expect("plain open")
            .query_row("SELECT uuid FROM ingest_checkpoints", (), |row| row.get(0))
            .expect("uuid");

        let storage = SqliteStorage::open_local(&path).await.expect("open");
        storage.ensure_schema().await.expect("upgrade");
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );
        drop(storage);

        let conn = rusqlite::Connection::open(&path).expect("plain open");
        let decimal = |a, b, c| Version::from_semver(a, b, c).expect("semver").value();
        assert_eq!(decimal(1, 2, 3), 1_000_002_000_000_003);
        assert_eq!(
            stored_semver(&conn, "snapshot_versions", "version", "scheme", "snapshot"),
            vec![
                (decimal(1, 2, 3), "semver_decimal".to_owned()),
                (
                    decimal(9222, 999_999, 2_097_151),
                    "semver_decimal".to_owned()
                ),
                (7, "git_ordinal".to_owned()),
            ]
        );
        assert_eq!(
            stored_semver(
                &conn,
                "ingest_checkpoints",
                "publication_mapping_version",
                "publication_mapping_scheme",
                "artifact_id",
            ),
            vec![(decimal(1, 2, 3), "semver_decimal".to_owned())]
        );
        let check: String = conn
            .query_row(
                "SELECT sql FROM sqlite_master WHERE name = 'ingest_checkpoints'",
                (),
                |row| row.get(0),
            )
            .expect("checkpoint sql");
        assert!(check.contains("'semver_decimal'"), "{check}");
        assert!(!check.contains("'semver_bitpack'"), "{check}");
        let kept: String = conn
            .query_row("SELECT uuid FROM ingest_checkpoints", (), |row| row.get(0))
            .expect("uuid");
        assert_eq!(kept, checkpoint_uuid, "the rebuild keeps the row's uuid");
        drop(conn);

        let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
        reopened.ensure_schema().await.expect("reopen is a no-op");
        drop(reopened);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        assert_eq!(
            stored_semver(&conn, "snapshot_versions", "version", "scheme", "snapshot")[0],
            (decimal(1, 2, 3), "semver_decimal".to_owned()),
            "a second open converts nothing again"
        );
    }

    /// A version 2 file with one bit-packed number the decimal form cannot
    /// hold (major 202411) and two that fit opens and is stamped current: the two
    /// are converted, the one keeps its number and its token, reading it
    /// refuses with a message that names it, reading the others works, and a
    /// second open changes nothing.
    #[tokio::test]
    async fn a_bitpacked_number_with_no_decimal_form_is_left_and_the_rest_converted() {
        use hylla_model::{ArtifactRef, ReleaseStamp, Version};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let over = bitpack(202_411, 0, 0);
        seed_version_2_bitpack_file(
            &path,
            &[
                ("main", 1_000_000, bitpack(1, 2, 3), "semver_bitpack"),
                ("dev", 2_000_000, over, "semver_bitpack"),
                ("main", 3_000_000, 7, "git_ordinal"),
            ],
            bitpack(4, 5, 6),
        );
        let decimal = |a, b, c| Version::from_semver(a, b, c).expect("semver").value();
        let expected_mappings = vec![
            (decimal(1, 2, 3), "semver_decimal".to_owned()),
            (over, "semver_bitpack".to_owned()),
            (7, "git_ordinal".to_owned()),
        ];

        let storage = SqliteStorage::open_local(&path).await.expect("open");
        storage
            .ensure_schema()
            .await
            .expect("one row over the limit opens");
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );

        let main = ArtifactRef::new("github.com/me/foo", "main").expect("main");
        let dev = ArtifactRef::new("github.com/me/foo", "dev").expect("dev");
        let mappings = storage.snapshot_versions(&main).await.expect("main reads");
        assert_eq!(
            mappings
                .iter()
                .map(|mapping| mapping.version)
                .collect::<Vec<_>>(),
            vec![
                Some(ReleaseStamp::semver_decimal(decimal(1, 2, 3))),
                Some(ReleaseStamp::git_ordinal(7)),
            ]
        );
        let checkpoint = storage
            .ingest_checkpoint(&main)
            .await
            .expect("checkpoint reads")
            .expect("checkpoint");
        assert_eq!(
            checkpoint
                .publication_mapping
                .and_then(|mapping| mapping.version),
            Some(ReleaseStamp::semver_decimal(decimal(4, 5, 6)))
        );
        let error = storage
            .snapshot_versions(&dev)
            .await
            .expect_err("the left row refuses when read");
        assert!(
            matches!(&error, SqliteError::CorruptRow(detail)
                if detail.contains("artifact github.com/me/foo")
                    && detail.contains("branch dev")
                    && detail.contains("snapshot 2000000")
                    && detail.contains("202411.0.0")
                    && detail.contains("9222")
                    && detail.contains("999999")),
            "{error:?}"
        );
        drop(storage);

        let conn = rusqlite::Connection::open(&path).expect("plain open");
        assert_eq!(
            stored_semver(&conn, "snapshot_versions", "version", "scheme", "snapshot"),
            expected_mappings
        );
        let check = checkpoint_table_sql(&conn);
        assert!(!check.contains("'semver_bitpack'"), "{check}");
        drop(conn);

        let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
        reopened.ensure_schema().await.expect("reopen is a no-op");
        drop(reopened);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        assert_eq!(
            stored_semver(&conn, "snapshot_versions", "version", "scheme", "snapshot"),
            expected_mappings,
            "a second open changes nothing"
        );
        assert_eq!(checkpoint_table_sql(&conn), check);
    }

    /// A checkpoint whose bit-packed minor (1000000) the decimal form cannot
    /// hold is left as it was, under a CHECK that still admits its token; the
    /// fitting mapping beside it is converted; reading the checkpoint refuses
    /// with a message that names it; a second open changes nothing.
    #[tokio::test]
    async fn a_checkpoint_with_no_decimal_form_is_left_under_a_check_that_admits_it() {
        use hylla_model::{ArtifactRef, ReleaseStamp, Version};

        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let over = bitpack(1, 1_000_000, 0);
        seed_version_2_bitpack_file(
            &path,
            &[("main", 1_000_000, bitpack(1, 2, 3), "semver_bitpack")],
            over,
        );
        let checkpoint_uuid: String = rusqlite::Connection::open(&path)
            .expect("plain open")
            .query_row("SELECT uuid FROM ingest_checkpoints", (), |row| row.get(0))
            .expect("uuid");

        let storage = SqliteStorage::open_local(&path).await.expect("open");
        storage
            .ensure_schema()
            .await
            .expect("a left checkpoint opens");
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );
        let main = ArtifactRef::new("github.com/me/foo", "main").expect("main");
        assert_eq!(
            storage
                .snapshot_versions(&main)
                .await
                .expect("the mapping reads")
                .into_iter()
                .map(|mapping| mapping.version)
                .collect::<Vec<_>>(),
            vec![Some(ReleaseStamp::semver_decimal(
                Version::from_semver(1, 2, 3).expect("semver").value()
            ))]
        );
        let error = storage
            .ingest_checkpoint(&main)
            .await
            .expect_err("the left checkpoint refuses when read");
        assert!(
            matches!(&error, SqliteError::IngestCheckpointCorrupt { artifact, detail }
                if artifact == &main
                    && detail.contains("branch main")
                    && detail.contains("snapshot 4000000")
                    && detail.contains("1.1000000.0")
                    && detail.contains("999999")),
            "{error:?}"
        );
        drop(storage);

        let conn = rusqlite::Connection::open(&path).expect("plain open");
        let stored = stored_semver(
            &conn,
            "ingest_checkpoints",
            "publication_mapping_version",
            "publication_mapping_scheme",
            "artifact_id",
        );
        assert_eq!(stored, vec![(over, "semver_bitpack".to_owned())]);
        let check = checkpoint_table_sql(&conn);
        assert!(check.contains("'semver_decimal'"), "{check}");
        assert!(check.contains("'semver_bitpack'"), "{check}");
        let kept: String = conn
            .query_row("SELECT uuid FROM ingest_checkpoints", (), |row| row.get(0))
            .expect("uuid");
        assert_eq!(kept, checkpoint_uuid, "the rebuild keeps the row's uuid");
        drop(conn);

        let reopened = SqliteStorage::open_local(&path).await.expect("reopen");
        reopened.ensure_schema().await.expect("reopen is a no-op");
        drop(reopened);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        assert_eq!(
            stored_semver(
                &conn,
                "ingest_checkpoints",
                "publication_mapping_version",
                "publication_mapping_scheme",
                "artifact_id",
            ),
            stored,
            "a second open changes nothing"
        );
        assert_eq!(checkpoint_table_sql(&conn), check);
    }

    /// The bit-packed token has no way into a write: every write binds the
    /// token of a [`hylla_model::VersionScheme`], and no scheme, stamp or
    /// mapping a caller can build or send carries that token. A CHECK that
    /// still admits it for a left row is never what keeps it out.
    #[test]
    fn no_write_request_can_carry_the_bitpacked_token() {
        use hylla_model::{ReleaseStamp, VersionScheme};

        assert!("semver_bitpack".parse::<VersionScheme>().is_err());
        let stamp = |scheme: &str| {
            serde_json::from_value::<ReleaseStamp>(
                serde_json::json!({"scheme": scheme, "value": 1}),
            )
        };
        assert_eq!(
            stamp("semver_decimal").expect("the control parses"),
            ReleaseStamp::semver_decimal(1)
        );
        assert!(stamp("semver_bitpack").is_err());
    }

    /// The version 3 step counts the rows it leaves, per table.
    #[test]
    fn the_version_3_step_counts_the_rows_it_leaves() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        seed_version_2_bitpack_file(
            &path,
            &[
                ("main", 1_000_000, bitpack(1, 2, 3), "semver_bitpack"),
                ("main", 2_000_000, bitpack(9223, 0, 0), "semver_bitpack"),
                ("dev", 2_000_000, bitpack(0, 1_000_000, 0), "semver_bitpack"),
            ],
            bitpack(2_097_151, 0, 0),
        );
        let mut conn = rusqlite::Connection::open(&path).expect("plain open");
        let tx = conn.transaction().expect("transaction");
        assert_eq!(
            convert_semver_bitpack(&tx).expect("the step"),
            [("snapshot_versions", 2), ("ingest_checkpoints", 1)]
        );
    }

    /// The open's warning is one line naming how many rows were left and in
    /// which table, and there is none when nothing was left.
    #[test]
    fn the_left_warning_names_each_table_that_kept_rows() {
        assert_eq!(
            semver_left_warning(&[("snapshot_versions", 0), ("ingest_checkpoints", 0)]),
            None
        );
        let line = semver_left_warning(&[("snapshot_versions", 2), ("ingest_checkpoints", 1)])
            .expect("a warning");
        assert!(line.contains("WARNING"), "{line}");
        assert!(line.contains("left 3 stored"), "{line}");
        assert!(line.contains("2 in snapshot_versions"), "{line}");
        assert!(line.contains("1 in ingest_checkpoints"), "{line}");
        assert!(!line.contains('\n'), "{line}");
        let line = semver_left_warning(&[("snapshot_versions", 0), ("ingest_checkpoints", 1)])
            .expect("a warning");
        assert!(!line.contains("snapshot_versions"), "{line}");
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
        let storage = SqliteStorage::open_local(&path).await.expect("open");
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

    /// Every schema object as `(type, name, table, stored text)`, in name order.
    fn schema_objects(
        conn: &rusqlite::Connection,
    ) -> Vec<(String, String, String, Option<String>)> {
        conn.prepare("SELECT type, name, tbl_name, sql FROM sqlite_master ORDER BY type, name")
            .expect("prepare")
            .query_map((), |row| {
                Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?))
            })
            .expect("objects")
            .collect::<Result<_, _>>()
            .expect("object")
    }

    /// Every row of each table in [`SNAPSHOT_COLUMN_TABLES`] the file holds,
    /// each as its values in column order, sorted within its table.
    fn snapshot_table_rows(
        conn: &rusqlite::Connection,
    ) -> Vec<(&'static str, Vec<Vec<rusqlite::types::Value>>)> {
        let mut tables = Vec::new();
        for table in SNAPSHOT_COLUMN_TABLES {
            let width = table_columns(conn, table).expect("columns").len();
            if width == 0 {
                continue;
            }
            let mut rows: Vec<Vec<rusqlite::types::Value>> = conn
                .prepare(&format!("SELECT * FROM {table}"))
                .expect("prepare")
                .query_map((), |row| (0..width).map(|i| row.get(i)).collect())
                .expect("rows")
                .collect::<Result<_, _>>()
                .expect("row");
            rows.sort_by_key(|row| format!("{row:?}"));
            tables.push((table, rows));
        }
        tables
    }

    /// A file written before version 4 names its snapshot columns
    /// `version_start` and `version_end`. It opens with `snapshot_start` and
    /// `snapshot_end` in every table, its rows unchanged, each key, index and
    /// trigger stored as a fresh file stores it, and the file stamped current.
    ///
    /// The old file is this build's own schema with the two columns renamed
    /// back, which is the shape an older build wrote: the rename changed only
    /// the names.
    #[tokio::test]
    async fn a_file_with_the_old_snapshot_column_names_opens_with_the_new_ones() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let dim = std::num::NonZeroU32::new(8).expect("dim");
        let open = || async {
            let storage = SqliteStorage::open_local(&path).await.expect("open");
            storage.configure_embedding_dim(dim).expect("dim");
            storage.ensure_schema().await.expect("schema");
            storage
                .ensure_work_receipt_schema()
                .await
                .expect("work schema");
            storage.ensure_vector_schema().await.expect("vector schema");
            storage
        };
        drop(open().await);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        conn.execute_batch(
            "INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                 snapshot_start, snapshot_end, content)
             VALUES ('artifact', 'github.com/me/foo', 'main', 'a', 'code.Function', 'a',
                     1000000, 2000000, 'old body');
             INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name,
                 snapshot_start, content)
             VALUES ('artifact', 'github.com/me/foo', 'main', 'a', 'code.Function', 'a',
                     2000000, 'new body');
             INSERT INTO edges (scope_kind, artifact_id, branch, from_id, to_id, edge_family,
                 relation_kind, algo_provenance, confidence, confidence_tier, snapshot_start)
             VALUES ('artifact', 'github.com/me/foo', 'main', 'a', 'b', 'calls', '',
                     'fixture', 1, 'extracted', 1000000);
             INSERT INTO node_embeddings (scope_kind, artifact_id, branch, node_id, facet,
                 embedding, snapshot_start, snapshot_end)
             VALUES ('artifact', 'github.com/me/foo', 'main', 'a', 'content', zeroblob(32),
                     1000000, 2000000);
             INSERT INTO summary_replacements_due (scope_kind, artifact_id, branch, node_id,
                 snapshot_start, generation_uuid, invalidated_at)
             VALUES ('artifact', 'github.com/me/foo', 'main', 'a', 1000000, 'g', 2000000);",
        )
        .expect("rows");
        let fresh_objects = schema_objects(&conn);
        let fresh_rows = snapshot_table_rows(&conn);
        assert!(
            fresh_rows.len() == SNAPSHOT_COLUMN_TABLES.len(),
            "every table is present: {fresh_rows:?}"
        );

        for table in SNAPSHOT_COLUMN_TABLES {
            for (old, new) in SNAPSHOT_COLUMN_RENAMES {
                if has_column(&conn, table, new).expect("column") {
                    conn.execute(
                        &format!("ALTER TABLE {table} RENAME COLUMN {new} TO {old}"),
                        (),
                    )
                    .expect("rename back");
                }
            }
        }
        conn.execute_batch("PRAGMA user_version = 3")
            .expect("stamp 3");
        let old_text: Vec<String> = schema_objects(&conn)
            .into_iter()
            .filter_map(|(_, _, _, sql)| sql)
            .collect();
        assert!(
            old_text.iter().any(|sql| sql.contains("version_start"))
                && !old_text
                    .iter()
                    .any(|sql| sql.contains("snapshot_start") || sql.contains("snapshot_end")),
            "the seeded file holds only the old names"
        );
        drop(conn);

        let storage = open().await;
        assert_eq!(
            storage.schema_version().await.expect("version"),
            CORPUS_SCHEMA_VERSION
        );
        drop(storage);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        for table in SNAPSHOT_COLUMN_TABLES {
            let columns = table_columns(&conn, table).expect("columns");
            assert!(
                !columns
                    .iter()
                    .any(|c| c == "version_start" || c == "version_end"),
                "{table}: {columns:?}"
            );
        }
        assert_eq!(schema_objects(&conn), fresh_objects);
        assert_eq!(snapshot_table_rows(&conn), fresh_rows);
        drop(conn);

        drop(open().await);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        assert_eq!(
            schema_objects(&conn),
            fresh_objects,
            "a second open changes nothing"
        );
    }

    /// A file at version 3 whose open fails after the rename, here on a vector
    /// width the file does not hold, is still stamped version 4, so a build
    /// that knows only version 3 refuses it rather than failing at its first
    /// query on a renamed column.
    #[tokio::test]
    async fn a_renamed_file_is_stamped_4_even_when_the_open_fails_after_the_rename() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        let open_at = |dim: u32| {
            let path = path.clone();
            async move {
                let storage = SqliteStorage::open_local(&path).await.expect("open");
                storage
                    .configure_embedding_dim(std::num::NonZeroU32::new(dim).expect("dim"))
                    .expect("dim");
                let opened = storage.ensure_schema().await;
                (storage, opened)
            }
        };
        let (storage, opened) = open_at(8).await;
        opened.expect("schema");
        storage.ensure_vector_schema().await.expect("vector schema");
        drop(storage);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        for table in SNAPSHOT_COLUMN_TABLES {
            for (old, new) in SNAPSHOT_COLUMN_RENAMES {
                if has_column(&conn, table, new).expect("column") {
                    conn.execute(
                        &format!("ALTER TABLE {table} RENAME COLUMN {new} TO {old}"),
                        (),
                    )
                    .expect("rename back");
                }
            }
        }
        conn.execute_batch("PRAGMA user_version = 3")
            .expect("stamp 3");
        drop(conn);

        let (storage, opened) = open_at(16).await;
        let err = opened.expect_err("a width the file does not hold fails the open");
        assert!(
            matches!(err, SqliteError::VectorDimMismatch { .. }),
            "{err:?}"
        );
        drop(storage);
        let conn = rusqlite::Connection::open(&path).expect("plain open");
        let stamp: i64 = conn
            .query_row("PRAGMA user_version", (), |row| row.get(0))
            .expect("stamp");
        assert_eq!(stamp, CORPUS_SCHEMA_VERSION);
        assert!(
            !table_columns(&conn, "nodes")
                .expect("columns")
                .iter()
                .any(|c| c == "version_start" || c == "version_end"),
            "control: the rename ran before the failure"
        );
    }

    /// The legacy store the stable-install test seeds, a `nodes` table with
    /// `version_start` and `version_end` and its keyword index, opens: the
    /// columns are renamed, the rows are kept and the keyword index still finds
    /// them.
    #[tokio::test]
    async fn the_stable_install_legacy_seed_opens_with_the_new_names() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = dir.path().join("hylla.db");
        rusqlite::Connection::open(&path)
            .expect("plain open")
            .execute_batch(
                "CREATE TABLE nodes (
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
                     split_label_json TEXT,
                     structural_only INTEGER NOT NULL DEFAULT 0 CHECK (structural_only IN (0, 1)),
                     uuid TEXT NOT NULL UNIQUE DEFAULT (lower(hex(randomblob(16)))),
                     PRIMARY KEY (scope_kind, artifact_id, branch, node_id, version_start)
                 );
                 CREATE VIRTUAL TABLE IF NOT EXISTS nodes_fts USING fts5(
                     node_id UNINDEXED,
                     name,
                     content,
                     content='nodes',
                     content_rowid='rowid'
                 );
                 CREATE TRIGGER IF NOT EXISTS nodes_fts_ai AFTER INSERT ON nodes BEGIN
                     INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
                 END;
                 CREATE TRIGGER IF NOT EXISTS nodes_fts_ad AFTER DELETE ON nodes BEGIN
                     INSERT INTO nodes_fts(nodes_fts, rowid, node_id, name, content) VALUES ('delete', old.rowid, old.node_id, old.name, old.content);
                 END;
                 CREATE TRIGGER nodes_fts_au AFTER UPDATE OF node_id, name, content ON nodes BEGIN
                     INSERT INTO nodes_fts(nodes_fts, rowid, node_id, name, content) VALUES ('delete', old.rowid, old.node_id, old.name, old.content);
                     INSERT INTO nodes_fts(rowid, node_id, name, content) VALUES (new.rowid, new.node_id, new.name, new.content);
                 END;
                 INSERT INTO nodes (scope_kind, artifact_id, branch, node_id, kind, name, version_start, content)
                 VALUES ('board', 'a', 'main', 'n1', 'card', 'first card', 1, 'alpha beta gamma'),
                        ('board', 'a', 'main', 'n2', 'card', 'second card', 1, 'delta epsilon'),
                        ('board', 'a', 'main', 'n3', 'card', 'third card', 1, 'zeta eta theta');",
            )
            .expect("legacy seed");

        let storage = SqliteStorage::open_local(&path).await.expect("open");
        storage.ensure_schema().await.expect("schema");
        drop(storage);

        let conn = rusqlite::Connection::open(&path).expect("plain open");
        let columns = table_columns(&conn, "nodes").expect("columns");
        assert!(
            columns.iter().any(|c| c == "snapshot_start")
                && columns.iter().any(|c| c == "snapshot_end")
                && !columns
                    .iter()
                    .any(|c| c == "version_start" || c == "version_end"),
            "{columns:?}"
        );
        let kept: Vec<(String, i64)> = conn
            .prepare(&format!(
                "SELECT node_id, snapshot_start FROM nodes WHERE {open} ORDER BY node_id",
                open = open_sql("")
            ))
            .expect("prepare")
            .query_map((), |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("row");
        assert_eq!(
            kept,
            vec![
                ("n1".to_owned(), 1),
                ("n2".to_owned(), 1),
                ("n3".to_owned(), 1)
            ]
        );
        let found: String = conn
            .query_row(
                "SELECT n.node_id FROM nodes_fts JOIN nodes AS n ON n.rowid = nodes_fts.rowid
                 WHERE nodes_fts MATCH 'epsilon'",
                (),
                |row| row.get(0),
            )
            .expect("keyword hit");
        assert_eq!(found, "n2");
    }

    /// `LEAN_OWN_OBJECTS` names every object a fresh Lean open makes, less
    /// those of the keyword index and the embedding queue, which have their
    /// own presence checks: a file that lacks any one of them is set up again.
    #[tokio::test]
    async fn the_lean_object_list_names_every_object_a_lean_open_makes() {
        let dir = tempfile::tempdir().expect("dir");
        let path = dir.path().join("work.db");
        hylla_test_support::board_format::create_lean_at(&path).expect("lean file");
        let storage = SqliteStorage::open_local_as(&path, crate::StoreRole::Work)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        assert_eq!(storage.board_format(), Some(BoardFormat::Lean));
        drop(storage);

        let conn = rusqlite::Connection::open(&path).expect("plain open");
        let mut made: Vec<String> = conn
            .prepare("SELECT name FROM sqlite_master ORDER BY name")
            .expect("prepare")
            .query_map((), |row| row.get(0))
            .expect("rows")
            .collect::<Result<_, _>>()
            .expect("row");
        made.retain(|name: &String| {
            !["sqlite_", "board_text", "board_embed_", "idx_board_embed_"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
        });
        let mut listed: Vec<String> = LEAN_OWN_OBJECTS.iter().map(|n| (*n).to_owned()).collect();
        listed.sort();
        assert_eq!(made, listed);
    }

    /// The board clock's CHECK keeps it a committed number: its multiple is
    /// the snapshot scale, written out in the table's text.
    #[test]
    fn the_board_clock_check_holds_the_snapshot_scale() {
        let rule = format!("last % {} = 0", hylla_model::Snapshot::SCALE);
        assert!(LEAN_TABLES_SQL.contains(&rule), "{rule}");
    }

    /// A file stamped Lean after the open's first read gets nothing from the
    /// Legacy schema steps: they refuse before their first statement.
    #[tokio::test]
    async fn the_schema_steps_refuse_a_file_stamped_lean_before_any_statement() {
        let dir = tempfile::tempdir().expect("dir");
        let storage =
            SqliteStorage::open_local_as(&dir.path().join("work.db"), crate::StoreRole::Work)
                .await
                .expect("open");
        let mut conn = rusqlite::Connection::open_in_memory().expect("raw");
        conn.execute_batch(&format!("PRAGMA user_version = {WORK_FORMAT_LEAN}"))
            .expect("stamp");
        let refused = hylla_sqlite::upgrade::guarded(
            &mut conn,
            |_| Ok::<_, SqliteError>(Probe::Due(())),
            |conn, (), leave| storage.schema_steps(conn, leave).map(drop),
        );
        assert!(
            matches!(refused, Err(SqliteError::NotBuiltForLean { .. })),
            "{refused:?}"
        );
        let objects: i64 = conn
            .query_row("SELECT count(*) FROM sqlite_master", (), |row| row.get(0))
            .expect("count");
        assert_eq!(objects, 0, "no object was made");
    }
}
