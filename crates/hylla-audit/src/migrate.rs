//! Versioned schema migrations driven by SQLite `PRAGMA user_version`.
//!
//! A fresh file opens at `user_version = 0`; [`migrate`] applies every step up
//! to [`SCHEMA_VERSION`] and stamps the new version. Re-opening an
//! already-current file is a no-op. A file whose version is *newer* than this
//! build fails loudly ([`AuditError::UnsupportedSchemaVersion`]) rather than
//! being read through stale column assumptions.
//!
//! Ten versions today: v1 (all four tables) + v2 (adds the `pct` fraction CHECK
//! to `contributions`, [`DDL_V2`]) + v3 (adds `workflow_admissions`, the spawn
//! lineage record, [`DDL_V3`]) + v4 (pins each admission's graph scope,
//! [`DDL_V4`]) + v5 (records the deny declaration a run applied, [`DDL_V5`]) +
//! v6 (a `uuid` on every row of every table, [`DDL_V6`]) + v7 (why a failed run
//! stopped, [`DDL_V7`]) + v8 (each finished workflow run's audit report,
//! [`DDL_V8`]) + v9 (every time in the one stored form, [`DDL_V9`]) + v10 (one
//! record per model call with its full bodies, [`DDL_V10`]).
//! Each future change appends a `DDL_V{n}` step
//! keyed on the pre-step version in [`migrate`] and bumps [`SCHEMA_VERSION`];
//! every shipped `DDL_V*` block is FROZEN once released — later reshapes are new
//! steps, never edits to an old block.

use hylla_sqlite::upgrade::{self, Probe, UpgradeLeave};
use hylla_sqlite::uuid_v4_default;
use rusqlite::{Connection, OptionalExtension, TransactionBehavior};

use crate::{AuditError, error::SealDriverError};

/// The schema version this build produces. Bumped once per shipped migration.
pub const SCHEMA_VERSION: i64 = 10;

/// The v1 DDL (all four audit tables) applied as one `execute_batch`. [`migrate`]
/// runs it and its `user_version` stamp in one transaction; every `CREATE` is
/// also `IF NOT EXISTS`, so a file an older build left half-built still opens.
///
/// Column contract (the durable audit store — FROZEN):
/// - `runs`: one finished agent run; `run_id` = caller-minted UUIDv7 PK;
///   `workflow_id`/`step_key`/`ended_ms` nullable; `usage_json` opaque JSON.
/// - `tool_calls`: the run's tool-call stream, composite PK `(run_id, seq)`;
///   `is_error` stored as `0`/`1` INTEGER; `result_digest` is a digest, never
///   the full payload; `result_bytes` accounts payload size.
/// - `contributions`: per-agent share of a region anchor, `pct` a FRACTION in
///   the closed range `[0.0, 1.0]` (the CHECK added by [`DDL_V2`]), never a
///   percent — see [`crate::Contribution::pct`].
/// - `gc_log`: one row per batch of a [`crate::AuditDb::gc`] or
///   [`crate::AuditDb::gc_model_calls`] pass — the durable NO-SILENT-CAP
///   journal of what retention pruned.
///
/// Child rows are NOT declared with SQL foreign keys: `gc` deletes children
/// explicitly (counting first) so it can REPORT exact prune counts rather than
/// relying on an unreported `ON DELETE CASCADE`.
pub(crate) const DDL_V1: &str = r#"
CREATE TABLE IF NOT EXISTS runs (
    run_id           TEXT PRIMARY KEY NOT NULL,
    workflow_id      TEXT,
    agent_id         TEXT NOT NULL,
    run_kind         TEXT NOT NULL,
    step_key         TEXT,
    harness          TEXT NOT NULL,
    model            TEXT NOT NULL,
    started_ms       INTEGER NOT NULL,
    ended_ms         INTEGER,
    outcome          TEXT NOT NULL,
    usage_json       TEXT NOT NULL,
    transcript_xxh64 TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS tool_calls (
    run_id        TEXT NOT NULL,
    seq           INTEGER NOT NULL,
    ts_ms         INTEGER NOT NULL,
    tool_name     TEXT NOT NULL,
    args_json     TEXT NOT NULL,
    result_digest TEXT NOT NULL,
    result_bytes  INTEGER NOT NULL,
    is_error      INTEGER NOT NULL CHECK (is_error IN (0, 1)),
    PRIMARY KEY (run_id, seq)
);

CREATE TABLE IF NOT EXISTS contributions (
    run_id              TEXT NOT NULL,
    step_key            TEXT,
    region_anchor_xxh64 TEXT NOT NULL,
    agent_id            TEXT NOT NULL,
    pct                 REAL NOT NULL
);

CREATE TABLE IF NOT EXISTS gc_log (
    gc_id        INTEGER PRIMARY KEY,
    ts_ms        INTEGER NOT NULL,
    retention    TEXT NOT NULL,
    pruned_runs  INTEGER NOT NULL,
    pruned_calls INTEGER NOT NULL
);
"#;

/// v2: locks the `contributions.pct` FRACTION contract at the storage layer with
/// `CHECK (pct >= 0 AND pct <= 1)` — defense-in-depth behind the fail-loud Rust
/// range check ([`crate::AuditDb::promote`] via `validate_contributions`) so a
/// percent-scaled leak (fusion `0..100`) cannot silently land as a 100x error,
/// even via a raw INSERT.
///
/// SQLite has no `ALTER TABLE ADD CONSTRAINT`, so the CHECK lands by table
/// REBUILD (create-checked → copy → drop → rename). The whole rebuild runs in an
/// EXPLICIT `BEGIN`/`COMMIT` (unlike the autocommitting [`DDL_V1`] batch): it must
/// be all-or-nothing so a crash mid-rebuild rolls back to intact v1 (the throwaway
/// connection drops → open txn rolls back) and the step re-runs WHOLE on the next
/// open — the `user_version = 2` stamp lands only after this batch commits.
///
/// FROZEN once released, like [`DDL_V1`]. Pre-existing rows that violate the new
/// CHECK (e.g. legacy percent-scaled `0..100` values from the guarded-against 100x
/// bug) fail the copy fail-loud ([`AuditError::Backend`]) — real corruption is
/// surfaced, the migration rolls back, never a silent clamp.
const DDL_V2: &str = r#"
BEGIN;
CREATE TABLE contributions_rebuilt (
    run_id              TEXT NOT NULL,
    step_key            TEXT,
    region_anchor_xxh64 TEXT NOT NULL,
    agent_id            TEXT NOT NULL,
    pct                 REAL NOT NULL CHECK (pct >= 0 AND pct <= 1)
);
INSERT INTO contributions_rebuilt (run_id, step_key, region_anchor_xxh64, agent_id, pct)
    SELECT run_id, step_key, region_anchor_xxh64, agent_id, pct FROM contributions;
DROP TABLE contributions;
ALTER TABLE contributions_rebuilt RENAME TO contributions;
COMMIT;
"#;

/// v3: `workflow_admissions` — the spawn-lineage row. Without it a fresh child
/// PROCESS reaches a workflow-start surface with no ancestry to recover and
/// starts at depth 0. See [`crate::AdmissionRecord`] in `model.rs`.
/// The rejection is typed and fail-closed; cross-process budget accounting is
/// not built — this table is lineage storage, not that ledger.
///
/// Additive `CREATE TABLE IF NOT EXISTS` — self-idempotent like [`DDL_V1`], so
/// no `column_exists`-style guard is needed (contrast an `ALTER`/`DROP` step,
/// which is not replay-safe); a crash between this batch and its `user_version`
/// stamp re-runs it whole and harmlessly.
///
/// Column contract (FROZEN once released):
/// - `workflow_run_id` PK = the ADMITTED workflow run (never an agent run id).
/// - `root_workflow_run_id` = lineage root; equals the PK for a top-level run.
/// - `parent_workflow_run_id` / `parent_agent_run_id` NULL only at the root, and
///   are DISTINCT domains — the parent workflow run vs the parent AGENT audit run
///   that reached the trigger surface.
/// - `depth` = STORED lineage data. **The column declares no maximum, no CHECK
///   and no default** — nothing is hardcoded; a RECURSION ceiling would
///   belong to the per-definition declaration, and `WorkflowDefinition` carries
///   no field for one. Ceilings on OTHER axes are untouched by that:
///   `MAX_NESTING` bounds one definition's graph shape and `loop.max_iterations`
///   bounds one loop's iterations, and neither counts spawns across processes.
/// - `definition_ancestry` = JSON array of definition ids. The intended
///   discipline is one append per workflow admission, UNENFORCED AT HEAD: the
///   sole minter, `hylla-runtime`'s `mint_root_admission`, serializes a
///   one-element array and no site appends to the column. The
///   `json_valid` CHECK rejects malformed text at the storage layer, so a reader
///   need not trust the column's shape.
/// - `capability_hash` = a HASH of the bound child capability, NEVER the
///   capability VALUE. A secret that reaches disk is a breach (D2-α); this column
///   must stay non-invertible so a lineage dump is not a credential dump.
/// - `created_ms` = admission wall-clock, for retention/GC reporting.
///
/// No SQL foreign keys, matching [`DDL_V1`]: GC counts and REPORTS what it prunes
/// rather than relying on an unreported cascade.
const DDL_V3: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_admissions (
    workflow_run_id        TEXT PRIMARY KEY NOT NULL,
    root_workflow_run_id   TEXT NOT NULL,
    parent_workflow_run_id TEXT,
    parent_agent_run_id    TEXT,
    depth                  INTEGER NOT NULL,
    definition_ancestry    TEXT NOT NULL CHECK (json_valid(definition_ancestry)),
    capability_hash        TEXT NOT NULL,
    created_ms             INTEGER NOT NULL
);
"#;

/// v4: pins the GRAPH SCOPE a capability was minted for — `artifact_id`,
/// `branch`, `snapshot`, all `NOT NULL`. See [`crate::AdmissionRecord`] in
/// `model.rs`. `branch` mirrors
/// `ArtifactRef`'s mandatory-non-empty contract — emptiness is
/// refused at the write boundary, which the schema cannot express.
///
/// SQLite cannot `ADD COLUMN ... NOT NULL` without a default, so the columns
/// land by table REBUILD in one explicit `BEGIN`/`COMMIT`, like [`DDL_V2`]: a
/// crash mid-rebuild rolls back to intact v3 and the step re-runs whole.
///
/// PRE-EXISTING ROWS ARE REFUSED, NOT BACKFILLED. A v3 admission carries no
/// scope and there is no defensible default — a `'main'` branch or a sentinel
/// artifact would fabricate authority nobody granted. The copy therefore selects
/// NULL into the three columns, so any surviving row trips `NOT NULL` fail-loud
/// ([`AuditError::Backend`]) and the whole migration rolls back with the v3 table
/// intact. An empty table copies zero rows and upgrades cleanly.
///
/// No `UNIQUE` index on `capability_hash`: collision is representable on disk and
/// [`crate::AdmissionLineage::Ambiguous`] is the reader's refusal for it.
///
/// FROZEN once released, like [`DDL_V1`].
const DDL_V4: &str = r#"
BEGIN;
CREATE TABLE workflow_admissions_rebuilt (
    workflow_run_id        TEXT PRIMARY KEY NOT NULL,
    root_workflow_run_id   TEXT NOT NULL,
    parent_workflow_run_id TEXT,
    parent_agent_run_id    TEXT,
    depth                  INTEGER NOT NULL,
    definition_ancestry    TEXT NOT NULL CHECK (json_valid(definition_ancestry)),
    capability_hash        TEXT NOT NULL,
    created_ms             INTEGER NOT NULL,
    artifact_id            TEXT NOT NULL,
    branch                 TEXT NOT NULL,
    snapshot               INTEGER NOT NULL
);
INSERT INTO workflow_admissions_rebuilt
    SELECT workflow_run_id, root_workflow_run_id, parent_workflow_run_id,
           parent_agent_run_id, depth, definition_ancestry, capability_hash,
           created_ms, NULL, NULL, NULL
    FROM workflow_admissions;
DROP TABLE workflow_admissions;
ALTER TABLE workflow_admissions_rebuilt RENAME TO workflow_admissions;
COMMIT;
"#;

/// v5: `runs.applied_deny_json` — the builtin-tool deny declaration a run
/// actually applied, so an EMPTY deny set (a full-shell spawn) is a recorded
/// choice rather than an accident.
///
/// NULLABLE WITH NO SQL DEFAULT, and that is the invariant, not an oversight. A
/// default would state that every pre-existing run deliberately denied that set;
/// NULL is the only honest reading of a row written before the column existed,
/// and it is what keeps EMPTY distinguishable from ABSENT.
///
/// `ALTER TABLE ADD COLUMN` is NOT self-idempotent (contrast [`DDL_V3`]) — a
/// replay after a crash between this batch and its stamp would trip a duplicate
/// column. The step is therefore guarded by [`v5_column_present`] rather than by
/// the batch's own shape.
///
/// FROZEN once released, like [`DDL_V1`].
const DDL_V5: &str = r#"
ALTER TABLE runs ADD COLUMN applied_deny_json TEXT;
"#;

/// Whether [`DDL_V5`]'s column is already present — the replay guard for a step
/// whose own SQL cannot express `IF NOT EXISTS`.
const V5_COLUMN_PRESENT: &str =
    "SELECT count(*) FROM pragma_table_info('runs') WHERE name = 'applied_deny_json'";

/// v6: a `uuid` on every row of every audit table — every Hylla row is
/// addressable by an opaque id independent of its natural key.
///
/// `NOT NULL UNIQUE` with a per-row expression default. SQLite's `ADD COLUMN`
/// accepts neither a `UNIQUE` constraint nor a parenthesised expression default,
/// so every table is REBUILT, all five in ONE explicit `BEGIN`/`COMMIT` like
/// [`DDL_V2`]: a crash mid-step rolls back to intact v5. Existing rows are
/// backfilled by the default as they are copied, so an upgraded row gets a
/// fresh uuid exactly once.
///
/// A rebuild is not self-idempotent — replaying it would re-mint every uuid —
/// so the step is guarded by [`v6_uuid_tables`]: all five tables carry the
/// column or none do, and anything else is corruption.
///
/// Each table keeps its v5 shape verbatim (constraints included) with `uuid`
/// appended LAST, so positional reads of the existing columns are unchanged.
/// `gc_id` is copied explicitly so the journal keeps its ids.
///
/// FROZEN once released, like [`DDL_V1`].
const DDL_V6: &str = concat!(
    r#"
BEGIN;
CREATE TABLE runs_v6 (
    run_id            TEXT PRIMARY KEY NOT NULL,
    workflow_id       TEXT,
    agent_id          TEXT NOT NULL,
    run_kind          TEXT NOT NULL,
    step_key          TEXT,
    harness           TEXT NOT NULL,
    model             TEXT NOT NULL,
    started_ms        INTEGER NOT NULL,
    ended_ms          INTEGER,
    outcome           TEXT NOT NULL,
    usage_json        TEXT NOT NULL,
    transcript_xxh64  TEXT NOT NULL,
    applied_deny_json TEXT,
    uuid              TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#"
);
INSERT INTO runs_v6 (run_id, workflow_id, agent_id, run_kind, step_key, harness, model,
                     started_ms, ended_ms, outcome, usage_json, transcript_xxh64,
                     applied_deny_json)
    SELECT run_id, workflow_id, agent_id, run_kind, step_key, harness, model,
           started_ms, ended_ms, outcome, usage_json, transcript_xxh64, applied_deny_json
    FROM runs;
DROP TABLE runs;
ALTER TABLE runs_v6 RENAME TO runs;

CREATE TABLE tool_calls_v6 (
    run_id        TEXT NOT NULL,
    seq           INTEGER NOT NULL,
    ts_ms         INTEGER NOT NULL,
    tool_name     TEXT NOT NULL,
    args_json     TEXT NOT NULL,
    result_digest TEXT NOT NULL,
    result_bytes  INTEGER NOT NULL,
    is_error      INTEGER NOT NULL CHECK (is_error IN (0, 1)),
    uuid          TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#",
    PRIMARY KEY (run_id, seq)
);
INSERT INTO tool_calls_v6 (run_id, seq, ts_ms, tool_name, args_json, result_digest,
                           result_bytes, is_error)
    SELECT run_id, seq, ts_ms, tool_name, args_json, result_digest, result_bytes, is_error
    FROM tool_calls;
DROP TABLE tool_calls;
ALTER TABLE tool_calls_v6 RENAME TO tool_calls;

CREATE TABLE contributions_v6 (
    run_id              TEXT NOT NULL,
    step_key            TEXT,
    region_anchor_xxh64 TEXT NOT NULL,
    agent_id            TEXT NOT NULL,
    pct                 REAL NOT NULL CHECK (pct >= 0 AND pct <= 1),
    uuid                TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#"
);
INSERT INTO contributions_v6 (run_id, step_key, region_anchor_xxh64, agent_id, pct)
    SELECT run_id, step_key, region_anchor_xxh64, agent_id, pct FROM contributions;
DROP TABLE contributions;
ALTER TABLE contributions_v6 RENAME TO contributions;

CREATE TABLE gc_log_v6 (
    gc_id        INTEGER PRIMARY KEY,
    ts_ms        INTEGER NOT NULL,
    retention    TEXT NOT NULL,
    pruned_runs  INTEGER NOT NULL,
    pruned_calls INTEGER NOT NULL,
    uuid         TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#"
);
INSERT INTO gc_log_v6 (gc_id, ts_ms, retention, pruned_runs, pruned_calls)
    SELECT gc_id, ts_ms, retention, pruned_runs, pruned_calls FROM gc_log;
DROP TABLE gc_log;
ALTER TABLE gc_log_v6 RENAME TO gc_log;

CREATE TABLE workflow_admissions_v6 (
    workflow_run_id        TEXT PRIMARY KEY NOT NULL,
    root_workflow_run_id   TEXT NOT NULL,
    parent_workflow_run_id TEXT,
    parent_agent_run_id    TEXT,
    depth                  INTEGER NOT NULL,
    definition_ancestry    TEXT NOT NULL CHECK (json_valid(definition_ancestry)),
    capability_hash        TEXT NOT NULL,
    created_ms             INTEGER NOT NULL,
    artifact_id            TEXT NOT NULL,
    branch                 TEXT NOT NULL,
    snapshot               INTEGER NOT NULL,
    uuid                   TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#"
);
INSERT INTO workflow_admissions_v6 (workflow_run_id, root_workflow_run_id,
                                    parent_workflow_run_id, parent_agent_run_id, depth,
                                    definition_ancestry, capability_hash, created_ms,
                                    artifact_id, branch, snapshot)
    SELECT workflow_run_id, root_workflow_run_id, parent_workflow_run_id,
           parent_agent_run_id, depth, definition_ancestry, capability_hash, created_ms,
           artifact_id, branch, snapshot
    FROM workflow_admissions;
DROP TABLE workflow_admissions;
ALTER TABLE workflow_admissions_v6 RENAME TO workflow_admissions;
COMMIT;
"#
);

/// v7: `runs.failure_detail` — why a run that did not succeed stopped, in the agent's own words.
/// The run dir holding its transcript and stderr is deleted after promotion, so without this
/// column the reason survives nowhere.
///
/// NULLABLE WITH NO DEFAULT: a row written before the column existed recorded no reason, and a
/// successful run has none.
///
/// Not self-idempotent, like [`DDL_V5`]; guarded by [`V7_COLUMN_PRESENT`].
///
/// FROZEN once released, like [`DDL_V1`].
const DDL_V7: &str = r#"
ALTER TABLE runs ADD COLUMN failure_detail TEXT;
"#;

/// Whether [`DDL_V7`]'s column is already present.
const V7_COLUMN_PRESENT: &str =
    "SELECT count(*) FROM pragma_table_info('runs') WHERE name = 'failure_detail'";

/// v8, the columns: `runs.workflow_run_id` names the WORKFLOW run that spawned an
/// agent (`workflow_id` names only the definition every run of it shares), and
/// `runs.output_bytes` the size of the answer it returned. Together they are what
/// an end-of-run audit reads its agents and their shares from.
///
/// NULLABLE WITH NO DEFAULT: a row written before the columns existed recorded
/// neither, and a live MCP session has neither.
///
/// `gc_log.pruned_workflow_audits` journals how many reports a pass removed. Its
/// zero default is TRUE for every older pass: no report existed before this step.
macro_rules! v8_columns_ddl {
    () => {
        r#"
ALTER TABLE runs ADD COLUMN workflow_run_id TEXT;
ALTER TABLE runs ADD COLUMN output_bytes INTEGER;
ALTER TABLE gc_log ADD COLUMN pruned_workflow_audits INTEGER NOT NULL DEFAULT 0;
"#
    };
}

/// v8, the table: `workflow_audits` — the end-of-run audit report of one
/// finished workflow run, keyed by that run. See [`crate::WorkflowAudit`] in
/// `model.rs`.
///
/// `report_json` is stored VERBATIM, never parsed here; the `json_valid` CHECK
/// refuses malformed text at the storage layer. The row carries a `uuid` like
/// every other audit row. `CREATE TABLE IF NOT EXISTS`, so it replays harmlessly.
macro_rules! v8_table_ddl {
    () => {
        concat!(
            r#"
CREATE TABLE IF NOT EXISTS workflow_audits (
    workflow_run_id TEXT PRIMARY KEY NOT NULL,
    workflow_id     TEXT NOT NULL,
    created_ms      INTEGER NOT NULL,
    report_json     TEXT NOT NULL CHECK (json_valid(report_json)),
    uuid            TEXT NOT NULL UNIQUE "#,
            uuid_v4_default!(),
            r#"
);
"#
        )
    };
}

/// v8: the columns, then the table. `ALTER TABLE ADD COLUMN` is not
/// self-idempotent, like [`DDL_V5`], so the step is guarded by
/// [`V8_COLUMN_PRESENT`]; once the columns exist only [`DDL_V8_TABLE`] runs.
///
/// FROZEN once released, like [`DDL_V1`].
const DDL_V8: &str = concat!(v8_columns_ddl!(), v8_table_ddl!());

/// The table half of [`DDL_V8`], for a replay after the columns landed.
const DDL_V8_TABLE: &str = v8_table_ddl!();

/// Whether [`DDL_V8`]'s columns are already present.
const V8_COLUMN_PRESENT: &str =
    "SELECT count(*) FROM pragma_table_info('runs') WHERE name = 'workflow_run_id'";

/// v9: every time moves from epoch milliseconds to the one stored time form
/// every Hylla database uses, RFC 3339 UTC with milliseconds
/// ([`hylla_sqlite::utc`]), and each `*_ms` column is renamed
/// for what it now holds: `runs.started_at`/`ended_at`, `tool_calls.at`,
/// `gc_log.at`, `workflow_admissions.created_at`, `workflow_audits.created_at`.
///
/// The five tables are REBUILT, like [`DDL_V6`], because SQLite can neither
/// change a column's type nor add a CHECK in place. Every row keeps its uuid
/// and `gc_id`, and every column keeps its position. A stored millisecond
/// value no four-digit year can hold has no stored form; [`migrate`] refuses
/// it by name before this step runs ([`v9_refuse_unstorable`]), so no time is lost
/// to a NULL.
///
/// FROZEN once released, like [`DDL_V1`].
const DDL_V9: &str = concat!(
    r#"
CREATE TABLE runs_v9 (
    run_id            TEXT PRIMARY KEY NOT NULL,
    workflow_id       TEXT,
    agent_id          TEXT NOT NULL,
    run_kind          TEXT NOT NULL,
    step_key          TEXT,
    harness           TEXT NOT NULL,
    model             TEXT NOT NULL,
    started_at        TEXT NOT NULL CHECK (length(started_at) = 24),
    ended_at          TEXT CHECK (ended_at IS NULL OR length(ended_at) = 24),
    outcome           TEXT NOT NULL,
    usage_json        TEXT NOT NULL,
    transcript_xxh64  TEXT NOT NULL,
    applied_deny_json TEXT,
    uuid              TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#",
    failure_detail    TEXT,
    workflow_run_id   TEXT,
    output_bytes      INTEGER
);
INSERT INTO runs_v9 (run_id, workflow_id, agent_id, run_kind, step_key, harness, model,
                     started_at, ended_at, outcome, usage_json, transcript_xxh64,
                     applied_deny_json, uuid, failure_detail, workflow_run_id, output_bytes)
    SELECT run_id, workflow_id, agent_id, run_kind, step_key, harness, model, "#,
    hylla_sqlite::utc_from_ms_sql!("started_ms"),
    ", ",
    hylla_sqlite::utc_from_ms_sql!("ended_ms"),
    r#",
           outcome, usage_json, transcript_xxh64, applied_deny_json, uuid, failure_detail,
           workflow_run_id, output_bytes
    FROM runs;
DROP TABLE runs;
ALTER TABLE runs_v9 RENAME TO runs;

CREATE TABLE tool_calls_v9 (
    run_id        TEXT NOT NULL,
    seq           INTEGER NOT NULL,
    at            TEXT NOT NULL CHECK (length(at) = 24),
    tool_name     TEXT NOT NULL,
    args_json     TEXT NOT NULL,
    result_digest TEXT NOT NULL,
    result_bytes  INTEGER NOT NULL,
    is_error      INTEGER NOT NULL CHECK (is_error IN (0, 1)),
    uuid          TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#",
    PRIMARY KEY (run_id, seq)
);
INSERT INTO tool_calls_v9 (run_id, seq, at, tool_name, args_json, result_digest,
                           result_bytes, is_error, uuid)
    SELECT run_id, seq, "#,
    hylla_sqlite::utc_from_ms_sql!("ts_ms"),
    r#", tool_name, args_json, result_digest, result_bytes,
           is_error, uuid
    FROM tool_calls;
DROP TABLE tool_calls;
ALTER TABLE tool_calls_v9 RENAME TO tool_calls;

CREATE TABLE gc_log_v9 (
    gc_id                  INTEGER PRIMARY KEY,
    at                     TEXT NOT NULL CHECK (length(at) = 24),
    retention              TEXT NOT NULL,
    pruned_runs            INTEGER NOT NULL,
    pruned_calls           INTEGER NOT NULL,
    uuid                   TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#",
    pruned_workflow_audits INTEGER NOT NULL DEFAULT 0
);
INSERT INTO gc_log_v9 (gc_id, at, retention, pruned_runs, pruned_calls, uuid,
                       pruned_workflow_audits)
    SELECT gc_id, "#,
    hylla_sqlite::utc_from_ms_sql!("ts_ms"),
    r#", retention, pruned_runs, pruned_calls, uuid,
           pruned_workflow_audits
    FROM gc_log;
DROP TABLE gc_log;
ALTER TABLE gc_log_v9 RENAME TO gc_log;

CREATE TABLE workflow_admissions_v9 (
    workflow_run_id        TEXT PRIMARY KEY NOT NULL,
    root_workflow_run_id   TEXT NOT NULL,
    parent_workflow_run_id TEXT,
    parent_agent_run_id    TEXT,
    depth                  INTEGER NOT NULL,
    definition_ancestry    TEXT NOT NULL CHECK (json_valid(definition_ancestry)),
    capability_hash        TEXT NOT NULL,
    created_at             TEXT NOT NULL CHECK (length(created_at) = 24),
    artifact_id            TEXT NOT NULL,
    branch                 TEXT NOT NULL,
    snapshot               INTEGER NOT NULL,
    uuid                   TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#"
);
INSERT INTO workflow_admissions_v9 (workflow_run_id, root_workflow_run_id,
                                    parent_workflow_run_id, parent_agent_run_id, depth,
                                    definition_ancestry, capability_hash, created_at,
                                    artifact_id, branch, snapshot, uuid)
    SELECT workflow_run_id, root_workflow_run_id, parent_workflow_run_id,
           parent_agent_run_id, depth, definition_ancestry, capability_hash, "#,
    hylla_sqlite::utc_from_ms_sql!("created_ms"),
    r#",
           artifact_id, branch, snapshot, uuid
    FROM workflow_admissions;
DROP TABLE workflow_admissions;
ALTER TABLE workflow_admissions_v9 RENAME TO workflow_admissions;

CREATE TABLE workflow_audits_v9 (
    workflow_run_id TEXT PRIMARY KEY NOT NULL,
    workflow_id     TEXT NOT NULL,
    created_at      TEXT NOT NULL CHECK (length(created_at) = 24),
    report_json     TEXT NOT NULL CHECK (json_valid(report_json)),
    uuid            TEXT NOT NULL UNIQUE "#,
    uuid_v4_default!(),
    r#"
);
INSERT INTO workflow_audits_v9 (workflow_run_id, workflow_id, created_at, report_json, uuid)
    SELECT workflow_run_id, workflow_id, "#,
    hylla_sqlite::utc_from_ms_sql!("created_ms"),
    r#", report_json, uuid
    FROM workflow_audits;
DROP TABLE workflow_audits;
ALTER TABLE workflow_audits_v9 RENAME TO workflow_audits;
"#
);

/// Every millisecond column [`DDL_V9`] converts, as `(table, column)`.
const V9_TIME_COLUMNS: [(&str, &str); 6] = [
    ("runs", "started_ms"),
    ("runs", "ended_ms"),
    ("tool_calls", "ts_ms"),
    ("gc_log", "ts_ms"),
    ("workflow_admissions", "created_ms"),
    ("workflow_audits", "created_ms"),
];

/// The first stored millisecond value in `table`.`column` that has no stored
/// time form, if any. Read before [`DDL_V9`] so a nullable column cannot
/// quietly convert a real time to NULL.
fn v9_unstorable(conn: &Connection, table: &str, column: &str) -> Result<Option<i64>, AuditError> {
    conn.query_row(
        &format!(
            "SELECT {column} FROM {table} WHERE {column} IS NOT NULL AND (\
             typeof({column}) <> 'integer' OR {column} < {min} OR {column} > {max}) LIMIT 1",
            min = hylla_sqlite::utc::MIN_MS,
            max = hylla_sqlite::utc::MAX_MS,
        ),
        (),
        |row| row.get(0),
    )
    .optional()
    .seal()
}

/// Refuses the v9 step, naming the first stored time it could not carry.
fn v9_refuse_unstorable(conn: &Connection) -> Result<(), AuditError> {
    for (table, column) in V9_TIME_COLUMNS {
        if let Some(value) = v9_unstorable(conn, table, column)? {
            return Err(AuditError::corrupt(format!(
                "{table}.{column} holds {value}, which no year from 0000 to 9999 can hold; \
                 the time-form step converts nothing until it is fixed"
            )));
        }
    }
    Ok(())
}

/// Whether [`DDL_V9`] has already landed on this file.
const V9_COLUMN_PRESENT: &str =
    "SELECT count(*) FROM pragma_table_info('runs') WHERE name = 'started_at'";

/// v10, the columns: `gc_log` journals how many model calls a pass compacted
/// (bodies removed, metadata kept) and how many it deleted whole. Their zero
/// default is TRUE for every older pass: no model call existed before this step.
macro_rules! v10_columns_ddl {
    () => {
        r#"
ALTER TABLE gc_log ADD COLUMN compacted_model_calls INTEGER NOT NULL DEFAULT 0;
ALTER TABLE gc_log ADD COLUMN pruned_model_calls INTEGER NOT NULL DEFAULT 0;
"#
    };
}

/// v10, the tables: one record per model call. See [`crate::ModelCallStart`],
/// [`crate::ModelCallEnd`] and [`crate::ModelCallRecord`] in `model.rs`.
///
/// `model_calls` holds what is kept for the long age: identity, outcome,
/// tokens, cost, and the size and digest of each body. `model_call_bodies`
/// holds the two bodies, verbatim and never parsed here, in their own table so
/// that removing them is one `DELETE` that leaves the metadata rows untouched.
///
/// The row is written before the request is sent (`outcome = 'pending'`, no
/// end) and finished after, so a call that never finished still has a record.
/// Every identity column but `call_id` is nullable: a call made outside a
/// workflow run has no run to name. `cost` NULL means unknown, never zero; each
/// token count NULL means the provider did not report it. `response_*` NULL
/// means no response body arrived.
///
/// The indexes serve retention by start time and the reads by run. No SQL
/// foreign key, matching [`DDL_V1`]. `CREATE ... IF NOT EXISTS`, so the tables
/// replay harmlessly.
macro_rules! v10_tables_ddl {
    () => {
        concat!(
            r#"
CREATE TABLE IF NOT EXISTS model_calls (
    call_id           TEXT PRIMARY KEY NOT NULL,
    label             TEXT NOT NULL,
    run_id            TEXT,
    workflow_run_id   TEXT,
    step_key          TEXT,
    item_id           TEXT,
    attempt           INTEGER CHECK (attempt IS NULL OR attempt >= 1),
    round             INTEGER CHECK (round IS NULL OR round >= 1),
    provider          TEXT NOT NULL,
    model             TEXT NOT NULL,
    endpoint          TEXT NOT NULL,
    started_at        TEXT NOT NULL CHECK (length(started_at) = 24),
    ended_at          TEXT CHECK (ended_at IS NULL OR length(ended_at) = 24),
    elapsed_ms        INTEGER CHECK (elapsed_ms IS NULL OR elapsed_ms >= 0),
    outcome           TEXT NOT NULL,
    http_status       INTEGER,
    error_detail      TEXT,
    prompt_tokens     INTEGER CHECK (prompt_tokens IS NULL OR prompt_tokens >= 0),
    completion_tokens INTEGER CHECK (completion_tokens IS NULL OR completion_tokens >= 0),
    total_tokens      INTEGER CHECK (total_tokens IS NULL OR total_tokens >= 0),
    reasoning_tokens  INTEGER CHECK (reasoning_tokens IS NULL OR reasoning_tokens >= 0),
    cost              REAL CHECK (cost IS NULL OR cost >= 0),
    usage_json        TEXT CHECK (usage_json IS NULL OR json_valid(usage_json)),
    request_bytes     INTEGER NOT NULL CHECK (request_bytes >= 0),
    response_bytes    INTEGER CHECK (response_bytes IS NULL OR response_bytes >= 0),
    request_xxh64     TEXT NOT NULL,
    response_xxh64    TEXT,
    compacted_at      TEXT CHECK (compacted_at IS NULL OR length(compacted_at) = 24),
    uuid              TEXT NOT NULL UNIQUE "#,
            uuid_v4_default!(),
            r#"
);
CREATE INDEX IF NOT EXISTS model_calls_started_at ON model_calls (started_at);
CREATE INDEX IF NOT EXISTS model_calls_run_id ON model_calls (run_id);
CREATE INDEX IF NOT EXISTS model_calls_workflow_run_id ON model_calls (workflow_run_id);

CREATE TABLE IF NOT EXISTS model_call_bodies (
    call_id       TEXT PRIMARY KEY NOT NULL,
    request_body  TEXT NOT NULL,
    response_body TEXT,
    uuid          TEXT NOT NULL UNIQUE "#,
            uuid_v4_default!(),
            r#"
);
"#
        )
    };
}

/// v10: the `gc_log` columns, then the two model-call tables. `ALTER TABLE ADD
/// COLUMN` is not self-idempotent, like [`DDL_V5`], so the step is guarded by
/// [`V10_COLUMN_PRESENT`]; once the columns exist only [`DDL_V10_TABLES`] runs.
///
/// FROZEN once released, like [`DDL_V1`].
const DDL_V10: &str = concat!(v10_columns_ddl!(), v10_tables_ddl!());

/// The table half of [`DDL_V10`], for a replay after the columns landed.
const DDL_V10_TABLES: &str = v10_tables_ddl!();

/// Whether [`DDL_V10`]'s columns are already present.
const V10_COLUMN_PRESENT: &str =
    "SELECT count(*) FROM pragma_table_info('gc_log') WHERE name = 'pruned_model_calls'";

/// The tables [`DDL_V6`] rebuilds, which is every table audit.db had at v6.
const V6_TABLES: [&str; 5] = [
    "runs",
    "tool_calls",
    "contributions",
    "gc_log",
    "workflow_admissions",
];

/// How many of [`V6_TABLES`] already carry [`DDL_V6`]'s `uuid` column.
const V6_UUID_TABLES: &str = "SELECT count(*) FROM (
    SELECT name FROM pragma_table_info('runs') WHERE name = 'uuid'
    UNION ALL SELECT name FROM pragma_table_info('tool_calls') WHERE name = 'uuid'
    UNION ALL SELECT name FROM pragma_table_info('contributions') WHERE name = 'uuid'
    UNION ALL SELECT name FROM pragma_table_info('gc_log') WHERE name = 'uuid'
    UNION ALL SELECT name FROM pragma_table_info('workflow_admissions') WHERE name = 'uuid'
)";

/// The one integer a statement that always answers one row returns.
fn integer(conn: &Connection, sql: &str) -> Result<i64, AuditError> {
    conn.query_row(sql, (), |row| row.get(0)).seal()
}

/// Reads the current `PRAGMA user_version` (0 on a fresh file).
fn user_version(conn: &Connection) -> Result<i64, AuditError> {
    integer(conn, "PRAGMA user_version")
}

/// Whether [`DDL_V5`] has already landed on this file.
fn v5_column_present(conn: &Connection) -> Result<bool, AuditError> {
    column_present(conn, V5_COLUMN_PRESENT)
}

/// Whether the column a `pragma_table_info` count query names is present.
fn column_present(conn: &Connection, query: &str) -> Result<bool, AuditError> {
    Ok(integer(conn, query)? > 0)
}

/// Whether [`DDL_V6`] has already landed: `false` when no table carries `uuid`,
/// `true` when all do. A partial set cannot come from the one-transaction step,
/// so it is refused rather than guessed at.
fn v6_uuid_tables(conn: &Connection) -> Result<bool, AuditError> {
    let present = integer(conn, V6_UUID_TABLES)?;
    match usize::try_from(present) {
        Ok(0) => Ok(false),
        Ok(n) if n == V6_TABLES.len() => Ok(true),
        _ => Err(AuditError::corrupt(format!(
            "{present} of {} audit tables {V6_TABLES:?} carry a uuid column; \
             the v6 step writes all or none",
            V6_TABLES.len()
        ))),
    }
}

/// [`AuditError::UnsupportedSchemaVersion`] for a version above
/// [`SCHEMA_VERSION`].
fn refuse_above_supported(found: i64) -> Result<(), AuditError> {
    if found > SCHEMA_VERSION {
        return Err(AuditError::UnsupportedSchemaVersion {
            found,
            supported: SCHEMA_VERSION,
        });
    }
    Ok(())
}

/// Migrates the connection's database up to [`SCHEMA_VERSION`].
///
/// Idempotent: a file already at the target version returns `Ok` untouched. A
/// file at a version this build does not know is refused with
/// [`AuditError::UnsupportedSchemaVersion`].
///
/// # Errors
/// Driver failures, or a `user_version` above [`SCHEMA_VERSION`].
pub(crate) fn migrate(conn: &mut Connection) -> Result<(), AuditError> {
    upgrade::guarded(conn, probe, |conn, (), leave| {
        apply_to(conn, SCHEMA_VERSION, leave)
    })
}

/// [`migrate`] for a database in a file: the switch to write-ahead mode, then
/// the pending steps, as ONE guarded upgrade. The file is changed only when
/// its journal mode is not WAL or a step is due; a current file already in WAL
/// is not written.
///
/// Written ahead, synced only at a checkpoint: a tool call's two rows wait on
/// no disk sync, which on a busy disk can take seconds, and a committed row
/// survives the app or serve ending however it ends. Only an OS crash or power
/// loss can lose the last rows before a checkpoint. The mode lives in the
/// file, so every process that opens it afterwards shares it; a rival holding
/// the file is waited out like any other lock.
///
/// # Errors
/// As [`migrate`], or [`AuditError::NotWriteAhead`].
pub(crate) fn migrate_file(conn: &mut Connection) -> Result<(), AuditError> {
    upgrade::guarded(&mut *conn, probe_file, |conn, steps_due, leave| {
        switch_to_wal(conn, leave)?;
        // Before the steps, which then commit as every later write does.
        conn.pragma_update(None, "synchronous", "NORMAL").seal()?;
        // Read again after the switch: a rival may have stamped the file
        // since the probe, with a step this build still owes or a version it
        // cannot read.
        if steps_due || probe(conn)? == Probe::Due(()) {
            apply_to(conn, SCHEMA_VERSION, leave)?;
        }
        Ok(())
    })?;
    // Per connection, so a file that needed nothing sets it too.
    conn.pragma_update(None, "synchronous", "NORMAL").seal()
}

/// [`probe`], and whether the journal mode is still to be switched. `Due`
/// carries whether a step is due as well.
///
/// # Errors
/// As [`probe`].
fn probe_file(conn: &Connection) -> Result<Probe<bool>, AuditError> {
    let steps_due = probe(conn)? == Probe::Due(());
    let mode: String = conn
        .query_row("PRAGMA journal_mode", (), |row| row.get(0))
        .seal()?;
    Ok(if steps_due || !mode.eq_ignore_ascii_case("wal") {
        Probe::Due(steps_due)
    } else {
        Probe::Current
    })
}

/// Puts the file in write-ahead mode. It changes the file, so it takes the
/// leave only [`upgrade::guarded`] makes.
///
/// # Errors
/// Driver failures, or [`AuditError::NotWriteAhead`] when SQLite keeps
/// another mode.
fn switch_to_wal(conn: &Connection, _leave: &UpgradeLeave) -> Result<(), AuditError> {
    let observed: String = conn
        .query_row("PRAGMA journal_mode=WAL", (), |row| row.get(0))
        .seal()?;
    if !observed.eq_ignore_ascii_case("wal") {
        return Err(AuditError::NotWriteAhead { observed });
    }
    Ok(())
}

/// Whether the file is below [`SCHEMA_VERSION`]. It takes no lock, so a
/// current file is opened by reads alone.
///
/// # Errors
/// Driver failures, or a `user_version` above [`SCHEMA_VERSION`].
fn probe(conn: &Connection) -> Result<Probe<()>, AuditError> {
    let found = user_version(conn)?;
    refuse_above_supported(found)?;
    Ok(if found == SCHEMA_VERSION {
        Probe::Current
    } else {
        Probe::Due(())
    })
}

/// Runs every step from the file's version up to `target`, which production
/// always gives as [`SCHEMA_VERSION`]; a test gives a lower one to make a file
/// of an earlier format.
///
/// # Errors
/// Driver failures, or a `user_version` above [`SCHEMA_VERSION`].
fn apply_to(conn: &mut Connection, target: i64, _leave: &UpgradeLeave) -> Result<(), AuditError> {
    // Several processes open one audit.db at once. Each step therefore reads
    // the version, runs, and stamps under ONE write lock: a process that read
    // an old version outside the lock would replay a rebuild over a newer
    // schema and stamp the file backwards. A step that fails or refuses drops
    // its transaction, which rolls it back.
    loop {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .seal()?;
        let v = user_version(&tx)?;
        refuse_above_supported(v)?;
        if v >= target {
            tx.commit().seal()?;
            return Ok(());
        }
        let step = match v {
            0 => DDL_V1,
            1 => in_open_tx(DDL_V2)?,
            // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
            2 => DDL_V3,
            3 => in_open_tx(DDL_V4)?,
            // ADD COLUMN cannot say IF NOT EXISTS, so the guard replaces the
            // self-idempotence the other additive steps get from their SQL.
            4 if v5_column_present(&tx)? => "",
            4 => DDL_V5,
            // A replayed rebuild would re-mint every uuid, so the guard is what
            // keeps an existing row's id stable.
            5 if v6_uuid_tables(&tx)? => "",
            5 => in_open_tx(DDL_V6)?,
            6 if column_present(&tx, V7_COLUMN_PRESENT)? => "",
            6 => DDL_V7,
            7 if column_present(&tx, V8_COLUMN_PRESENT)? => DDL_V8_TABLE,
            7 => DDL_V8,
            8 if column_present(&tx, V9_COLUMN_PRESENT)? => "",
            8 => {
                v9_refuse_unstorable(&tx)?;
                DDL_V9
            }
            9 if column_present(&tx, V10_COLUMN_PRESENT)? => DDL_V10_TABLES,
            9 => DDL_V10,
            // Unreachable while SCHEMA_VERSION == 10: every gap has a step above.
            other => {
                return Err(AuditError::corrupt(format!(
                    "no migration step from schema version {other}"
                )));
            }
        };
        tx.execute_batch(step).seal()?;
        // `PRAGMA user_version = ?` rejects a bound parameter; the value is a
        // trusted in-crate step counter, never user input.
        tx.execute_batch(&format!("PRAGMA user_version = {}", v + 1))
            .seal()?;
        tx.commit().seal()?;
    }
}

/// A frozen step's statements without its own `BEGIN`/`COMMIT`, for running
/// inside the step transaction [`migrate`] already holds; a nested `BEGIN` is
/// a driver error.
fn in_open_tx(ddl: &'static str) -> Result<&'static str, AuditError> {
    ddl.trim()
        .strip_prefix("BEGIN;")
        .and_then(|body| body.strip_suffix("COMMIT;"))
        .ok_or_else(|| AuditError::corrupt("a rebuild step is not one BEGIN/COMMIT block"))
}

/// FILE-BACKED only. An in-memory database cannot observe a real pre-existing
/// on-disk file, so a migration suite run on `:memory:` proves nothing about the
/// upgrade path it claims to lock.
#[cfg(test)]
mod tests {
    use super::*;

    /// Opens a real file db at `dir/audit.db`, returning a live connection.
    fn file_conn(dir: &std::path::Path) -> Connection {
        Connection::open(dir.join("audit.db")).expect("open file db")
    }

    fn scalar_i64(conn: &Connection, sql: &str) -> i64 {
        conn.query_row(sql, (), |row| row.get(0))
            .expect("one integer row")
    }

    /// Every row a one-column statement answers, in its order.
    fn column<T: rusqlite::types::FromSql>(conn: &Connection, sql: &str) -> Vec<T> {
        conn.prepare(sql)
            .unwrap_or_else(|e| panic!("{sql}: {e}"))
            .query_map((), |row| row.get(0))
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows")
    }

    /// Seeds a real v3 file (schema + stamp) so the v3 -> v4 step is exercised
    /// against the shape that actually shipped, never a hand-modelled one.
    fn seed_v3(conn: &Connection) {
        conn.execute_batch(DDL_V1).expect("v1");
        conn.execute_batch(DDL_V2).expect("v2");
        conn.execute_batch(DDL_V3).expect("v3");
        conn.execute_batch("PRAGMA user_version = 3")
            .expect("stamp");
    }

    /// Seeds a real v4 file (schema + stamp) so the v4 -> v5 step is exercised
    /// against the shape that actually shipped, never a hand-modelled one.
    fn seed_v4(conn: &Connection) {
        seed_v3(conn);
        conn.execute_batch(DDL_V4).expect("v4");
        conn.execute_batch("PRAGMA user_version = 4")
            .expect("stamp");
    }

    /// Over a made-up file of every earlier format: the probe says due; after
    /// the apply it says current; and a second apply, on the now current file,
    /// leaves its bytes as they were.
    #[test]
    fn every_earlier_format_is_due_once_and_a_current_file_is_left_alone() {
        let leave = UpgradeLeave::for_test();
        for format in 0..=SCHEMA_VERSION {
            let dir = tempfile::tempdir().expect("tempdir");
            let mut conn = file_conn(dir.path());
            apply_to(&mut conn, format, &leave).expect("make the earlier format");
            assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), format);
            let due = probe(&conn).expect("probe");
            assert_eq!(
                due == Probe::Due(()),
                format < SCHEMA_VERSION,
                "format {format}: the probe answered {due:?}"
            );

            migrate(&mut conn).expect("upgrade");
            assert_eq!(
                probe(&conn).expect("probe"),
                Probe::Current,
                "format {format}: still due after its apply"
            );

            let before = std::fs::read(dir.path().join("audit.db")).expect("read the file");
            apply_to(&mut conn, SCHEMA_VERSION, &leave).expect("apply on a current file");
            let after = std::fs::read(dir.path().join("audit.db")).expect("read the file");
            assert!(
                before == after,
                "format {format}: an apply changed a current file"
            );
        }
    }

    /// The public open upgrades a made-up file of every earlier format: the
    /// handle it returns writes a run and reads it back, and a second, plain
    /// connection reads this build's version from the file.
    #[tokio::test]
    async fn the_public_open_upgrades_every_earlier_format() {
        for format in 0..SCHEMA_VERSION {
            let dir = tempfile::tempdir().expect("tempdir");
            {
                let mut conn = file_conn(dir.path());
                apply_to(&mut conn, format, &UpgradeLeave::for_test())
                    .expect("make the earlier format");
                assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), format);
            }
            let path =
                camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8");

            let db = crate::AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
                .await
                .unwrap_or_else(|e| panic!("format {format}: the open failed: {e}"));
            let written = crate::RunMeta {
                run_id: "run-after-upgrade".to_owned(),
                workflow_id: None,
                agent_id: "agent".to_owned(),
                run_kind: "enrichment".to_owned(),
                step_key: Some("s1".to_owned()),
                harness: "claude".to_owned(),
                model: "opus".to_owned(),
                started_ms: 1,
                ended_ms: Some(1_001),
                outcome: "ok".to_owned(),
                usage_json: r#"{"in":10,"out":20}"#.to_owned(),
                transcript_xxh64: "deadbeef".to_owned(),
                applied_deny_json: None,
                failure_detail: None,
                workflow_run_id: None,
                output_bytes: None,
            };
            db.promote(&written, &[], &[])
                .await
                .unwrap_or_else(|e| panic!("format {format}: a run could not be written: {e}"));
            assert_eq!(
                db.run("run-after-upgrade").await.expect("read the run"),
                Some(written),
                "format {format}: the run written through the opened handle"
            );
            drop(db);

            let seen = file_conn(dir.path());
            assert_eq!(
                scalar_i64(&seen, "PRAGMA user_version"),
                SCHEMA_VERSION,
                "format {format}: the open left the file at an earlier format"
            );
        }
    }

    /// A fresh file lands on the current schema, and the new lineage table is
    /// real (queryable), not merely stamped.
    #[test]
    fn fresh_file_opens_at_current_version_with_workflow_admissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        migrate(&mut conn).expect("migrate");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
        assert_eq!(
            scalar_i64(&conn, "SELECT count(*) FROM workflow_admissions"),
            0
        );
    }

    /// The three scope columns exist and are declared NOT NULL. A column that
    /// could be absent would leave admission nothing to decide against; the
    /// declaration itself is the invariant — read off `table_info`, not
    /// inferred from an INSERT. What admit compares and on which arm:
    /// crates/hylla-runtime/src/admission.rs, `admit`'s docstring.
    #[test]
    fn v4_scope_columns_exist_and_are_declared_not_null() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        migrate(&mut conn).expect("migrate");
        for column in ["artifact_id", "branch", "snapshot"] {
            let notnull = scalar_i64(
                &conn,
                &format!(
                    "SELECT \"notnull\" FROM pragma_table_info('workflow_admissions') \
                     WHERE name = '{column}'"
                ),
            );
            assert_eq!(notnull, 1, "{column} must be NOT NULL");
        }
    }

    /// The DATABASE refuses a scope-less admission — not a Rust-side check that a
    /// raw writer could route around.
    #[test]
    fn insert_omitting_any_scope_column_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        migrate(&mut conn).expect("migrate");
        let full = [
            ("artifact_id", "'art'"),
            ("branch", "'main'"),
            ("snapshot", "7"),
        ];
        for omitted in ["artifact_id", "branch", "snapshot"] {
            let kept: Vec<_> = full.iter().filter(|(n, _)| *n != omitted).collect();
            let names: Vec<&str> = kept.iter().map(|(n, _)| *n).collect();
            let values: Vec<&str> = kept.iter().map(|(_, v)| *v).collect();
            conn.execute_batch(&format!(
                "INSERT INTO workflow_admissions (workflow_run_id, root_workflow_run_id, \
                 depth, definition_ancestry, capability_hash, created_at, {}) \
                 VALUES ('w-{omitted}','w-{omitted}',0,'[]','h','1970-01-01T00:00:00.001Z',{})",
                names.join(", "),
                values.join(", ")
            ))
            .expect_err("a row missing a scope column is not a scoped capability");
        }
        assert_eq!(
            scalar_i64(&conn, "SELECT count(*) FROM workflow_admissions"),
            0
        );
    }

    /// A migration that read the version while a rival was mid-step must not
    /// replay that step over the rival's result. The rival holds the write lock
    /// through its v4 step and a scoped row; replaying v4 over it would copy the
    /// row without its scope and fail, or stamp the file backwards.
    #[test]
    fn a_migration_waits_for_a_rivals_step_instead_of_replaying_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut rival = file_conn(dir.path());
        seed_v3(&rival);
        let wait = std::time::Duration::from_secs(30);
        rival.busy_timeout(wait).expect("rival busy timeout");
        let tx = rival
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .expect("rival lock");
        tx.execute_batch(in_open_tx(DDL_V4).expect("v4 body"))
            .expect("rival v4");
        tx.execute_batch(
            "INSERT INTO workflow_admissions VALUES \
             ('w1','w1',NULL,NULL,0,'[\"d\"]','h',9,'art','main',7); \
             PRAGMA user_version = 4;",
        )
        .expect("rival row and stamp");

        let mut late = file_conn(dir.path());
        late.busy_timeout(wait).expect("busy timeout");
        let migrating = std::thread::spawn(move || migrate(&mut late));
        // Long enough for the late migration to read the version, if it reads
        // outside the lock.
        std::thread::sleep(std::time::Duration::from_millis(500));
        tx.commit().expect("rival commit");

        migrating
            .join()
            .expect("thread")
            .expect("the late migration resumes after the rival's step");
        assert_eq!(scalar_i64(&rival, "PRAGMA user_version"), SCHEMA_VERSION);
        assert_eq!(
            scalar_i64(
                &rival,
                "SELECT count(*) FROM workflow_admissions WHERE artifact_id = 'art'"
            ),
            1,
            "the rival's scoped row survives"
        );
    }

    /// A v3 admission carries no scope and none can be invented, so the step
    /// REFUSES rather than backfilling authority nobody granted — and the v3 row
    /// survives the rollback intact.
    #[test]
    fn pre_v4_admission_row_refuses_to_migrate_and_survives() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_v3(&conn);
        conn.execute_batch(
            "INSERT INTO workflow_admissions VALUES ('w1','w1',NULL,NULL,0,'[\"d\"]','h',9)",
        )
        .expect("seed v3 admission");

        migrate(&mut conn).expect_err("scope-less row cannot migrate");

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), 3);
        assert_eq!(
            scalar_i64(&conn, "SELECT count(*) FROM workflow_admissions"),
            1
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT count(*) FROM pragma_table_info('workflow_admissions')"
            ),
            8
        );
    }

    /// An EMPTY v3 admissions table upgrades cleanly: the refusal is about rows
    /// that cannot be scoped, never about the step itself.
    #[test]
    fn empty_v3_admissions_table_upgrades_past_4() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_v3(&conn);
        migrate(&mut conn).expect("upgrade");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
    }

    /// A staged v4 file carrying a real `runs` row upgrades, the row survives,
    /// and its deny declaration reads NULL. NULL is the point: a row written
    /// before the column existed applied no declaration, and a value here would
    /// describe a policy that run never ran — collapsing EMPTY (a recorded
    /// full-shell choice) into ABSENT.
    #[test]
    fn staged_v4_run_row_survives_and_its_deny_declaration_reads_null() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_v4(&conn);
        conn.execute_batch(
            "INSERT INTO runs VALUES ('r1','wf','a','agent','s','claude','opus',1,2,'ok','{}','xh')",
        )
        .expect("seed run");

        migrate(&mut conn).expect("upgrade");

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
        let rows: Vec<(String, Option<String>)> = conn
            .prepare("SELECT run_id, applied_deny_json FROM runs")
            .expect("prepare")
            .query_map((), |row| Ok((row.get(0)?, row.get(1)?)))
            .expect("read back")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(
            rows,
            [("r1".to_owned(), None)],
            "a pre-v5 row applied no declaration; any value here is fabricated"
        );
    }

    /// The column carries no SQL default, so nothing can backfill a policy onto
    /// rows that never applied one — read off `table_info`, not inferred from an
    /// INSERT.
    #[test]
    fn deny_declaration_column_is_nullable_with_no_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        migrate(&mut conn).expect("migrate");
        let declared: (i64, Option<String>) = conn
            .query_row(
                "SELECT \"notnull\", dflt_value FROM pragma_table_info('runs') \
                 WHERE name = 'applied_deny_json'",
                (),
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .expect("the column exists");
        assert_eq!(declared, (0, None));
    }

    /// GUARD: `ADD COLUMN` has no `IF NOT EXISTS`, so replaying the v5 step over
    /// a file that already carries the column must re-enter cleanly — the exact
    /// state a crash between the step and its stamp leaves.
    #[test]
    fn replaying_the_v5_step_over_a_migrated_file_re_enters_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        migrate(&mut conn).expect("migrate");
        conn.execute_batch(
            "INSERT INTO runs (run_id, agent_id, run_kind, harness, model, started_at, \
             outcome, usage_json, transcript_xxh64, applied_deny_json) \
             VALUES ('r1','a','agent','claude','opus','1970-01-01T00:00:00.001Z','ok','{}', \
             'xh','[]')",
        )
        .expect("seed run");
        conn.execute_batch("PRAGMA user_version = 4")
            .expect("rewind");

        migrate(&mut conn).expect("replayed v5 step");

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
        assert_eq!(
            column::<Option<String>>(&conn, "SELECT applied_deny_json FROM runs"),
            [Some("[]".to_owned())]
        );
    }

    /// A real v2 file's existing `runs` rows survive byte-identical across every
    /// later step. A migration that reshapes unrelated data silently is the
    /// failure this locks out.
    #[test]
    fn real_v2_file_upgrades_preserving_runs_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        conn.execute_batch(DDL_V1).expect("v1");
        conn.execute_batch(DDL_V2).expect("v2");
        conn.execute_batch("PRAGMA user_version = 2")
            .expect("stamp");
        conn.execute_batch(
            "INSERT INTO runs VALUES ('r1','wf','a','agent','s','claude','opus',1,2,'ok','{}','xh')",
        )
        .expect("seed run");

        migrate(&mut conn).expect("upgrade");

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
        let rows: Vec<(String, String, String)> = conn
            .prepare("SELECT * FROM runs")
            .expect("prepare")
            .query_map((), |row| Ok((row.get(0)?, row.get(10)?, row.get(11)?)))
            .expect("read back")
            .collect::<Result<_, _>>()
            .expect("rows");
        assert_eq!(rows, [("r1".to_owned(), "{}".to_owned(), "xh".to_owned())]);
    }

    /// FNV-1a over a DDL block. A byte-LENGTH lock passes any edit that keeps
    /// the count — renaming a column, swapping two constraints — which is the
    /// edit a freeze exists to catch; a digest does not.
    const fn ddl_digest(block: &str) -> u64 {
        let bytes = block.as_bytes();
        let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
        let mut i = 0;
        while i < bytes.len() {
            hash ^= bytes[i] as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
            i += 1;
        }
        hash
    }

    /// EVERY shipped DDL block is FROZEN: editing one diverges existing installs
    /// (which never re-run it) from fresh ones, and no suite anywhere else can
    /// see that divergence — an upgraded file and a fresh file would simply have
    /// different schemas. Reshapes belong in a NEW `DDL_V{n}` step.
    #[test]
    fn every_shipped_ddl_block_is_frozen() {
        for (name, block, digest) in [
            ("DDL_V1", DDL_V1, 0x7284_6ed6_a28e_15c0_u64),
            ("DDL_V2", DDL_V2, 0xa50c_2d11_d6d7_d24d),
            ("DDL_V3", DDL_V3, 0xff9c_b844_5fcb_cba1),
            ("DDL_V4", DDL_V4, 0x3884_9298_93f6_d90d),
            ("DDL_V5", DDL_V5, 0xbe4d_8615_ecec_126d),
            ("DDL_V6", DDL_V6, 0x0635_f936_c01d_9ffc),
            ("DDL_V9", DDL_V9, 0x3c5f_f8e5_8db5_90db),
        ] {
            assert_eq!(
                ddl_digest(block),
                digest,
                "{name} was edited, not appended to"
            );
        }
        assert!(!DDL_V1.contains("workflow_admissions"));
        assert!(!DDL_V2.contains("workflow_admissions"));
    }

    /// Crash-replay safety: the stamp lands only AFTER the step's batch, so a
    /// re-entry must re-run the same step harmlessly.
    #[test]
    fn migrate_twice_on_the_same_file_succeeds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        migrate(&mut conn).expect("first");
        migrate(&mut conn).expect("second");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);

        // Un-stamp a v5-shaped file to force v3 onward to re-execute against
        // their own tables. A v6 file cannot sit at stamp 2 — the v6 rebuild
        // commits only after stamp 5 — so the rewind starts from v5's shape;
        // the v6 replay is `replaying_the_v6_step_keeps_every_existing_uuid`.
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_v5(&conn);
        conn.execute_batch("PRAGMA user_version = 2")
            .expect("rewind");
        migrate(&mut conn).expect("replayed v3 onward");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
    }

    /// The `depth` column stores 4096 unchanged — the DDL declares no ceiling
    /// below it — and `definition_ancestry` is CHECK-gated JSON, so a
    /// reader never trusts that column's shape.
    #[test]
    fn depth_is_unbounded_data_and_ancestry_must_be_valid_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        migrate(&mut conn).expect("migrate");
        let columns = "workflow_run_id, root_workflow_run_id, parent_workflow_run_id, \
                       parent_agent_run_id, depth, definition_ancestry, capability_hash, \
                       created_at, artifact_id, branch, snapshot";
        let at = "'1970-01-01T00:00:00.007Z'";
        conn.execute_batch(&format!(
            "INSERT INTO workflow_admissions ({columns}) \
             VALUES ('w1','w0',NULL,NULL,4096,'[\"d\"]','h',{at},'art','main',1)"
        ))
        .expect("deep lineage is accepted, not capped");
        assert_eq!(
            scalar_i64(&conn, "SELECT depth FROM workflow_admissions"),
            4096
        );
        let err = conn
            .execute_batch(&format!(
                "INSERT INTO workflow_admissions ({columns}) \
                 VALUES ('w2','w0',NULL,NULL,1,'not-json','h',{at},'art','main',1)"
            ))
            .expect_err("malformed ancestry rejected at the storage layer");
        assert!(err.to_string().contains("CHECK"), "{err}");
    }

    /// Seeds a real v5 file (schema + stamp): the last shape shipped without uuids.
    fn seed_v5(conn: &Connection) {
        seed_v4(conn);
        conn.execute_batch(DDL_V5).expect("v5");
        conn.execute_batch("PRAGMA user_version = 5")
            .expect("stamp");
    }

    /// One row in every v5 table, written the way a v5 build wrote them.
    fn populate_v5(conn: &Connection) {
        conn.execute_batch(
            "INSERT INTO runs (run_id, workflow_id, agent_id, run_kind, step_key, harness, \
             model, started_ms, ended_ms, outcome, usage_json, transcript_xxh64, \
             applied_deny_json) \
             VALUES ('old-r1','wf','a','agent','s','claude','opus',1,2,'ok','{}','xh','[]'); \
             INSERT INTO runs (run_id, agent_id, run_kind, harness, model, started_ms, \
             outcome, usage_json, transcript_xxh64) \
             VALUES ('old-r2','a','agent','claude','opus',3,'ok','{}','xh2'); \
             INSERT INTO tool_calls (run_id, seq, ts_ms, tool_name, args_json, \
             result_digest, result_bytes, is_error) \
             VALUES ('old-r1',0,1,'t','{}','d',3,0), ('old-r1',1,2,'t','{}','d',4,1); \
             INSERT INTO contributions (run_id, step_key, region_anchor_xxh64, agent_id, pct) \
             VALUES ('old-r1','s','cafe','a',0.5), ('old-r1','s','cafe','b',0.5); \
             INSERT INTO gc_log (gc_id, ts_ms, retention, pruned_runs, pruned_calls) \
             VALUES (41, 5, 'forever', 0, 0); \
             INSERT INTO workflow_admissions (workflow_run_id, root_workflow_run_id, \
             parent_workflow_run_id, parent_agent_run_id, depth, definition_ancestry, \
             capability_hash, created_ms, artifact_id, branch, snapshot) \
             VALUES ('old-w1','old-w1',NULL,NULL,0,'[\"d\"]','h',9,'art','main',1);",
        )
        .expect("populate v5");
    }

    /// Every user table in `sqlite_master` — read off the file, never a list kept
    /// here, so a table added later is covered the moment it exists.
    fn user_tables(conn: &Connection) -> Vec<String> {
        column(
            conn,
            "SELECT name FROM sqlite_master WHERE type = 'table' \
             AND name NOT LIKE 'sqlite_%' ORDER BY name",
        )
    }

    /// `(table, uuid)` for every row of every user table, in rowid order.
    fn every_uuid(conn: &Connection) -> Vec<(String, Option<String>)> {
        let mut out = Vec::new();
        for table in user_tables(conn) {
            // A table with no readable uuid column fails in `column`, naming
            // the statement.
            let uuids: Vec<Option<String>> =
                column(conn, &format!("SELECT uuid FROM {table} ORDER BY rowid"));
            out.extend(uuids.into_iter().map(|uuid| (table.clone(), uuid)));
        }
        out
    }

    fn is_v4_uuid(s: &str) -> bool {
        let b = s.as_bytes();
        b.len() == 36
            && b.iter().enumerate().all(|(i, c)| match i {
                8 | 13 | 18 | 23 => *c == b'-',
                _ => c.is_ascii_digit() || (b'a'..=b'f').contains(c),
            })
            && b[14] == b'4'
            && b"89ab".contains(&b[19])
    }

    /// The observable: every table declares `uuid NOT NULL UNIQUE`, and
    /// every row holds a distinct, v4-shaped value. Every table must hold a row,
    /// or an empty table would pass without a single uuid being read.
    fn assert_every_row_carries_a_unique_uuid(conn: &Connection) {
        let tables = user_tables(conn);
        assert!(!tables.is_empty(), "no tables enumerated");
        for table in &tables {
            let notnull = scalar_i64(
                conn,
                &format!(
                    "SELECT \"notnull\" FROM pragma_table_info('{table}') WHERE name = 'uuid'"
                ),
            );
            assert_eq!(notnull, 1, "{table}.uuid must be declared NOT NULL");
            let unique_indexes = scalar_i64(
                conn,
                &format!(
                    "SELECT count(*) FROM pragma_index_list('{table}') AS il \
                     JOIN pragma_index_info(il.name) AS ii \
                     WHERE il.\"unique\" = 1 AND ii.name = 'uuid' \
                     AND (SELECT count(*) FROM pragma_index_info(il.name)) = 1"
                ),
            );
            assert_eq!(unique_indexes, 1, "{table}.uuid must be declared UNIQUE");
        }
        let all = every_uuid(conn);
        for table in &tables {
            assert!(
                all.iter().any(|(t, _)| t == table),
                "{table} holds no row, so none of its uuids were read"
            );
        }
        let mut seen = std::collections::HashSet::new();
        for (table, uuid) in &all {
            let uuid = uuid
                .as_deref()
                .unwrap_or_else(|| panic!("{table} row has a NULL uuid"));
            assert!(is_v4_uuid(uuid), "{table} uuid {uuid:?} is not a v4 uuid");
            assert!(seen.insert(uuid.to_owned()), "{table} uuid {uuid} repeats");
        }
    }

    /// Writes one row through every production insert path `AuditDb` has.
    async fn write_through_every_insert_path(db: &crate::AuditDb, tag: &str) {
        let live = format!("{tag}-live");
        db.start_live_run(&crate::LiveRunStart {
            run_id: live.clone(),
            workflow_id: None,
            agent_id: "a".to_owned(),
            run_kind: "native_mcp".to_owned(),
            step_key: None,
            harness: "codex".to_owned(),
            model: "m".to_owned(),
            started_ms: 10,
        })
        .await
        .expect("live run");
        db.start_live_tool_call(
            &live,
            &crate::LiveToolCallStart {
                ts_ms: 11,
                tool_name: "t".to_owned(),
                args_json: "{}".to_owned(),
            },
        )
        .await
        .expect("live call");
        let promoted = crate::RunMeta {
            run_id: format!("{tag}-promoted"),
            workflow_id: Some("wf".to_owned()),
            agent_id: "a".to_owned(),
            run_kind: "agent".to_owned(),
            step_key: Some("s".to_owned()),
            harness: "claude".to_owned(),
            model: "m".to_owned(),
            started_ms: 20,
            ended_ms: Some(21),
            outcome: "ok".to_owned(),
            usage_json: "{}".to_owned(),
            transcript_xxh64: "xh".to_owned(),
            applied_deny_json: None,
            failure_detail: None,
            workflow_run_id: Some(format!("{tag}-wf")),
            output_bytes: Some(3),
        };
        let call = |seq| crate::ToolCallRecord {
            seq,
            ts_ms: 20 + seq,
            tool_name: "t".to_owned(),
            args_json: "{}".to_owned(),
            result_digest: "d".to_owned(),
            result_bytes: 1,
            is_error: false,
        };
        let contribution = |agent: &str| crate::Contribution {
            step_key: None,
            region_anchor_xxh64: "cafe".to_owned(),
            agent_id: agent.to_owned(),
            pct: 0.5,
        };
        db.promote(
            &promoted,
            &[call(0), call(1)],
            &[contribution("a"), contribution("b")],
        )
        .await
        .expect("promote");
        let mut retried = promoted.clone();
        retried.run_id = format!("{tag}-retried");
        db.promote_if_absent(&retried, &[call(0)], &[contribution("a")])
            .await
            .expect("promote_if_absent");
        db.gc(crate::Retention::Forever, 30).await.expect("gc");
        db.record_workflow_audit(&crate::WorkflowAudit {
            workflow_run_id: format!("{tag}-wf"),
            workflow_id: "wf".to_owned(),
            created_ms: 50,
            report_json: "{}".to_owned(),
        })
        .await
        .expect("workflow audit");
        db.record_admission(&crate::AdmissionRecord {
            workflow_run_id: format!("{tag}-wf"),
            root_workflow_run_id: format!("{tag}-wf"),
            parent_workflow_run_id: None,
            parent_agent_run_id: None,
            depth: 0,
            definition_ancestry: r#"["d"]"#.to_owned(),
            capability_hash: "h".to_owned(),
            created_ms: 40,
            artifact_id: "art".to_owned(),
            branch: "main".to_owned(),
            snapshot: 1,
        })
        .await
        .expect("admission");
        let call_id = format!("{tag}-call");
        db.begin_model_call(&model_call_start(&call_id, &format!("{tag}-promoted")))
            .await
            .expect("model call begin");
        db.finish_model_call(&call_id, &model_call_end())
            .await
            .expect("model call finish");
    }

    /// A begun model call of `run_id`, every identity field set.
    fn model_call_start(call_id: &str, run_id: &str) -> crate::ModelCallStart {
        crate::ModelCallStart {
            call_id: call_id.to_owned(),
            label: "api".to_owned(),
            run_id: Some(run_id.to_owned()),
            workflow_run_id: Some("wf-run".to_owned()),
            step_key: Some("s".to_owned()),
            item_id: Some("node-1".to_owned()),
            attempt: Some(1),
            round: Some(1),
            provider: "local".to_owned(),
            model: "m".to_owned(),
            endpoint: "chat/completions".to_owned(),
            started_ms: 60,
            request_body: r#"{"model":"m"}"#.to_owned(),
            request_xxh64: "rq".to_owned(),
        }
    }

    /// A successful end for [`model_call_start`].
    fn model_call_end() -> crate::ModelCallEnd {
        crate::ModelCallEnd {
            ended_ms: 61,
            elapsed_ms: 1,
            outcome: crate::ModelCallOutcome::Ok,
            http_status: Some(200),
            error_detail: None,
            prompt_tokens: Some(3),
            completion_tokens: Some(2),
            total_tokens: Some(5),
            reasoning_tokens: None,
            cost: None,
            usage_json: Some(r#"{"total_tokens":5}"#.to_owned()),
            response_body: Some(r#"{"choices":[]}"#.to_owned()),
            response_xxh64: Some("rs".to_owned()),
        }
    }

    /// A fresh file: every row written through every production insert path
    /// carries a distinct uuid the writer never supplied.
    #[tokio::test]
    async fn fresh_file_rows_from_every_insert_path_carry_unique_uuids() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = crate::AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open");
        write_through_every_insert_path(&db, "fresh").await;
        let conn = file_conn(dir.path());
        assert_eq!(
            user_tables(&conn),
            [
                "contributions",
                "gc_log",
                "model_call_bodies",
                "model_calls",
                "runs",
                "tool_calls",
                "workflow_admissions",
                "workflow_audits"
            ]
        );
        assert_every_row_carries_a_unique_uuid(&conn);
    }

    /// A populated v5 file opened through the real open path: every pre-existing
    /// row is backfilled with a distinct uuid, every row survives, and rows
    /// written afterwards get their own.
    #[tokio::test]
    async fn populated_v5_file_upgrades_with_a_unique_uuid_on_every_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        {
            let conn = file_conn(dir.path());
            seed_v5(&conn);
            populate_v5(&conn);
        }
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = crate::AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open upgrades");
        let conn = file_conn(dir.path());
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
        // A table a later step added arrives empty, and the oracle below reads a
        // uuid out of every table, so it gets one row of its own.
        db.record_workflow_audit(&crate::WorkflowAudit {
            workflow_run_id: "after-upgrade".to_owned(),
            workflow_id: "wf".to_owned(),
            created_ms: 50,
            report_json: "{}".to_owned(),
        })
        .await
        .expect("workflow audit");
        db.begin_model_call(&model_call_start("after-upgrade-call", "old-r1"))
            .await
            .expect("model call");
        assert_every_row_carries_a_unique_uuid(&conn);

        // The upgrade kept every row and every value, not just the count.
        for (sql, expected) in [
            ("SELECT count(*) FROM runs", 2),
            ("SELECT count(*) FROM tool_calls", 2),
            ("SELECT count(*) FROM contributions", 2),
            ("SELECT gc_id FROM gc_log", 41),
            ("SELECT count(*) FROM workflow_admissions", 1),
            (
                "SELECT count(*) FROM runs WHERE run_id = 'old-r1' AND \
                 applied_deny_json = '[]' AND transcript_xxh64 = 'xh'",
                1,
            ),
            (
                "SELECT count(*) FROM tool_calls WHERE run_id = 'old-r1' AND seq = 1 \
                 AND is_error = 1 AND result_bytes = 4",
                1,
            ),
        ] {
            assert_eq!(scalar_i64(&conn, sql), expected, "{sql}");
        }
        // Upgraded constraints still bind.
        conn.execute_batch(
            "INSERT INTO contributions (run_id, region_anchor_xxh64, agent_id, pct) \
             VALUES ('x','h','a',2.0)",
        )
        .expect_err("pct CHECK survives the rebuild");
        conn.execute_batch(
            "INSERT INTO tool_calls (run_id, seq, at, tool_name, args_json, \
             result_digest, result_bytes, is_error) \
             VALUES ('old-r1',1,'1970-01-01T00:00:00.001Z','t','{}','d',1,0)",
        )
        .expect_err("tool_calls primary key survives the rebuild");

        write_through_every_insert_path(&db, "after").await;
        assert_every_row_carries_a_unique_uuid(&conn);
    }

    /// A crash between the v6 rebuild and its stamp re-enters step 5. The guard
    /// must skip the rebuild, or every row would silently get a new identity.
    #[test]
    fn replaying_the_v6_step_keeps_every_existing_uuid() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_v5(&conn);
        populate_v5(&conn);
        migrate(&mut conn).expect("upgrade");
        let before = every_uuid(&conn);
        conn.execute_batch("PRAGMA user_version = 5")
            .expect("rewind");

        migrate(&mut conn).expect("replayed v6 step");

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
        assert_eq!(every_uuid(&conn), before);
    }

    /// A v6 file gains `failure_detail` with its old rows reading NULL (they recorded no reason),
    /// and a crash between the v7 step and its stamp re-enters cleanly.
    #[test]
    fn a_v6_file_gains_failure_detail_and_the_step_replays_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_v5(&conn);
        populate_v5(&conn);
        conn.execute_batch(in_open_tx(DDL_V6).expect("v6 body"))
            .expect("v6");
        conn.execute_batch("PRAGMA user_version = 6")
            .expect("stamp");
        let runs = scalar_i64(&conn, "SELECT count(run_id) FROM runs");
        assert!(runs > 0, "the upgrade must range over real rows");

        migrate(&mut conn).expect("upgrade");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT count(run_id) FROM runs WHERE failure_detail IS NULL"
            ),
            runs
        );

        conn.execute_batch("PRAGMA user_version = 6")
            .expect("rewind");
        migrate(&mut conn).expect("replayed v7 step");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
    }

    /// A v7 file gains the two `runs` columns, NULL on its old rows, and
    /// `workflow_audits`; a crash between the v8 step and its stamp re-enters
    /// without losing a report already written.
    #[test]
    fn a_v7_file_gains_workflow_audits_and_the_step_replays_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_v5(&conn);
        populate_v5(&conn);
        conn.execute_batch(in_open_tx(DDL_V6).expect("v6 body"))
            .expect("v6");
        conn.execute_batch(DDL_V7).expect("v7");
        conn.execute_batch("PRAGMA user_version = 7")
            .expect("stamp");
        let runs = scalar_i64(&conn, "SELECT count(run_id) FROM runs");
        assert!(runs > 0, "the upgrade must range over real rows");
        assert!(!user_tables(&conn).contains(&"workflow_audits".to_owned()));

        migrate(&mut conn).expect("upgrade");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT count(run_id) FROM runs \
                 WHERE workflow_run_id IS NULL AND output_bytes IS NULL"
            ),
            runs,
            "a run written before v8 recorded neither, and says so"
        );
        let passes = scalar_i64(&conn, "SELECT count(gc_id) FROM gc_log");
        assert!(passes > 0, "the upgrade must range over a journaled pass");
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT count(gc_id) FROM gc_log WHERE pruned_workflow_audits = 0"
            ),
            passes,
            "a pass journaled before v8 removed no report, because none existed"
        );
        conn.execute_batch(
            "INSERT INTO workflow_audits (workflow_run_id, workflow_id, created_at, report_json) \
             VALUES ('wf-run', 'wf', '1970-01-01T00:00:00.001Z', '{}')",
        )
        .expect("the new table takes a report");
        let err = conn
            .execute_batch(
                "INSERT INTO workflow_audits (workflow_run_id, workflow_id, created_at, \
                 report_json) VALUES ('wf-bad', 'wf', '1970-01-01T00:00:00.001Z', 'not json')",
            )
            .expect_err("the report column holds JSON only");
        assert!(err.to_string().contains("CHECK"), "{err}");

        conn.execute_batch("PRAGMA user_version = 7")
            .expect("rewind");
        migrate(&mut conn).expect("replayed v8 step");
        assert_eq!(
            scalar_i64(&conn, "SELECT count(workflow_run_id) FROM workflow_audits"),
            1,
            "a replayed step keeps the report already written"
        );
    }

    /// Seeds a real v8 file holding one row in every table, every time in
    /// epoch millis, the way a v8 build wrote them.
    fn seed_populated_v8(conn: &Connection) {
        seed_v5(conn);
        populate_v5(conn);
        conn.execute_batch(in_open_tx(DDL_V6).expect("v6 body"))
            .expect("v6");
        conn.execute_batch(DDL_V7).expect("v7");
        conn.execute_batch(DDL_V8).expect("v8");
        conn.execute_batch(
            "INSERT INTO workflow_audits (workflow_run_id, workflow_id, created_ms, report_json) \
             VALUES ('old-wr', 'wf', 1760051560503, '{}'); \
             PRAGMA user_version = 8;",
        )
        .expect("v8 report and stamp");
    }

    /// A populated v8 file moves every time to the one stored form in place:
    /// same instants, same uuids, same `gc_id`, same row counts, and the Rust
    /// API reads the same millis back.
    #[tokio::test]
    async fn a_v8_file_moves_every_time_to_the_stored_form_keeping_every_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let before = {
            let conn = file_conn(dir.path());
            seed_populated_v8(&conn);
            every_uuid(&conn)
        };
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = crate::AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open upgrades");
        let conn = file_conn(dir.path());
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), SCHEMA_VERSION);
        assert_eq!(every_uuid(&conn), before, "every row keeps its uuid");

        let texts = |sql: &str| column::<Option<String>>(&conn, sql);
        assert_eq!(
            texts("SELECT started_at FROM runs ORDER BY run_id"),
            [
                Some("1970-01-01T00:00:00.001Z".to_owned()),
                Some("1970-01-01T00:00:00.003Z".to_owned())
            ]
        );
        assert_eq!(
            texts("SELECT ended_at FROM runs ORDER BY run_id"),
            [Some("1970-01-01T00:00:00.002Z".to_owned()), None],
            "an absent end stays absent"
        );
        assert_eq!(
            texts("SELECT at FROM tool_calls ORDER BY seq"),
            [
                Some("1970-01-01T00:00:00.001Z".to_owned()),
                Some("1970-01-01T00:00:00.002Z".to_owned())
            ]
        );
        assert_eq!(
            texts("SELECT at FROM gc_log WHERE gc_id = 41"),
            [Some("1970-01-01T00:00:00.005Z".to_owned())]
        );
        assert_eq!(
            texts("SELECT created_at FROM workflow_admissions"),
            [Some("1970-01-01T00:00:00.009Z".to_owned())]
        );
        assert_eq!(
            texts("SELECT created_at FROM workflow_audits"),
            [Some("2025-10-09T23:12:40.503Z".to_owned())]
        );
        for table in [
            "runs",
            "tool_calls",
            "gc_log",
            "workflow_admissions",
            "workflow_audits",
        ] {
            assert_eq!(
                scalar_i64(
                    &conn,
                    &format!(
                        "SELECT count(*) FROM pragma_table_info('{table}') \
                         WHERE name LIKE '%\\_ms' ESCAPE '\\'"
                    )
                ),
                0,
                "{table} keeps no millisecond column"
            );
        }

        let run = db.run("old-r1").await.expect("read").expect("run");
        assert_eq!((run.started_ms, run.ended_ms), (1, Some(2)));
        let calls = db.tool_calls("old-r1", None).await.expect("calls").items;
        assert_eq!(calls.iter().map(|c| c.ts_ms).collect::<Vec<_>>(), [1, 2]);
        assert_eq!(
            db.workflow_audit("old-wr")
                .await
                .expect("read")
                .expect("report")
                .created_ms,
            1_760_051_560_503
        );
    }

    /// A stored millisecond value no four-digit year can hold refuses the v9
    /// step by name, with the v8 file left exactly as it was.
    #[test]
    fn an_unstorable_v8_time_refuses_the_v9_step_untouched() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_populated_v8(&conn);
        conn.execute_batch(&format!(
            "UPDATE runs SET ended_ms = {} WHERE run_id = 'old-r1'",
            hylla_sqlite::utc::MAX_MS + 1
        ))
        .expect("plant an unstorable end");

        let err = migrate(&mut conn).expect_err("refused");
        assert!(
            matches!(&err, AuditError::CorruptRow { run_id: None, detail } if detail.contains("runs.ended_ms")),
            "{err:?}"
        );
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), 8);
        assert_eq!(
            scalar_i64(&conn, "SELECT ended_ms FROM runs WHERE run_id = 'old-r1'"),
            hylla_sqlite::utc::MAX_MS + 1
        );
    }

    /// Every time a fresh file stores is the one stored form, written through
    /// every production insert path.
    #[tokio::test]
    async fn every_stored_time_is_the_one_form() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = crate::AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open");
        write_through_every_insert_path(&db, "form").await;
        let conn = file_conn(dir.path());
        let mut read = 0;
        for (table, name) in [
            ("runs", "started_at"),
            ("runs", "ended_at"),
            ("tool_calls", "at"),
            ("gc_log", "at"),
            ("workflow_admissions", "created_at"),
            ("workflow_audits", "created_at"),
            ("model_calls", "started_at"),
            ("model_calls", "ended_at"),
        ] {
            for text in column::<Option<String>>(
                &conn,
                &format!("SELECT {name} FROM {table} WHERE {name} IS NOT NULL"),
            )
            .into_iter()
            .flatten()
            {
                hylla_sqlite::utc::parse(&text)
                    .unwrap_or_else(|e| panic!("{table}.{name} {text:?}: {e}"));
                read += 1;
            }
        }
        assert!(read >= 8, "every time column held a time: {read}");
    }

    /// Uniqueness under WRITERS THAT OVERLAP, on the on-disk substrate that is
    /// the production one. The `UNIQUE` index makes a repeat a loud refusal
    /// rather than a silent double, but a refusal nobody has watched is not a
    /// proof, and a per-row default evaluated once per STATEMENT would look
    /// correct in every single-row test above. Each task drives every insert
    /// path, so all five tables are written concurrently.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn overlapping_writers_on_one_file_mint_distinct_uuids() {
        const WRITERS: usize = 8;

        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = crate::AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open");

        let mut handles = Vec::new();
        for writer in 0..WRITERS {
            let db = db.clone();
            handles.push(tokio::spawn(async move {
                write_through_every_insert_path(&db, &format!("race-{writer}")).await;
            }));
        }
        for handle in handles {
            handle.await.expect("task join");
        }

        let conn = file_conn(dir.path());
        assert_every_row_carries_a_unique_uuid(&conn);
        // Distinctness over an empty table is vacuous; every writer's rows must
        // actually be on disk for the assertion above to have ranged over them.
        assert_eq!(
            scalar_i64(&conn, "SELECT count(run_id) FROM runs"),
            (WRITERS * 3) as i64
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT count(gc_id) FROM gc_log"),
            WRITERS as i64
        );
    }

    /// Some tables carrying `uuid` and others not cannot come from the
    /// one-transaction step, so the migration refuses instead of guessing.
    #[test]
    fn a_partial_uuid_column_set_refuses_to_migrate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_v5(&conn);
        conn.execute_batch("ALTER TABLE gc_log ADD COLUMN uuid TEXT")
            .expect("partial column");

        let err = migrate(&mut conn).expect_err("partial set is corruption");

        assert!(
            matches!(err, AuditError::CorruptRow { run_id: None, detail: ref m } if m.contains("1 of 5")),
            "got {err:?}"
        );
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), 5);
    }

    /// Seeds a real v9 file holding one row in every v9 table, the way a v9
    /// build left them.
    fn seed_populated_v9(conn: &Connection) {
        seed_populated_v8(conn);
        conn.execute_batch(DDL_V9).expect("v9");
        conn.execute_batch("PRAGMA user_version = 9")
            .expect("stamp");
    }

    /// Every row of `table`, read through `columns` only, in rowid order.
    fn rows_of(
        conn: &Connection,
        table: &str,
        columns: &[String],
    ) -> Vec<Vec<rusqlite::types::Value>> {
        let sql = format!("SELECT {} FROM {table} ORDER BY rowid", columns.join(", "));
        let mut statement = conn.prepare(&sql).unwrap_or_else(|e| panic!("{sql}: {e}"));
        let width = columns.len();
        statement
            .query_map((), |row| {
                (0..width)
                    .map(|i| row.get::<_, rusqlite::types::Value>(i))
                    .collect::<rusqlite::Result<Vec<_>>>()
            })
            .expect("query")
            .collect::<Result<_, _>>()
            .expect("rows")
    }

    /// The columns of `table`, read off the file, in declared order.
    fn columns_of(conn: &Connection, table: &str) -> Vec<String> {
        column(
            conn,
            &format!("SELECT name FROM pragma_table_info('{table}') ORDER BY cid"),
        )
    }

    /// A fresh file lands at v10 with both model-call tables, their indexes,
    /// and the two new `gc_log` counters defaulting to zero.
    #[test]
    fn a_fresh_file_has_both_model_call_tables_at_v10() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        migrate(&mut conn).expect("migrate");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), 10);
        let tables = user_tables(&conn);
        for table in ["model_calls", "model_call_bodies"] {
            assert!(
                tables.contains(&table.to_owned()),
                "{table} missing: {tables:?}"
            );
        }
        assert_eq!(
            column::<String>(
                &conn,
                "SELECT name FROM sqlite_master WHERE type = 'index' \
                 AND tbl_name = 'model_calls' AND name NOT LIKE 'sqlite_%' ORDER BY name"
            ),
            [
                "model_calls_run_id",
                "model_calls_started_at",
                "model_calls_workflow_run_id"
            ]
        );
        for counter in ["compacted_model_calls", "pruned_model_calls"] {
            let declared: (i64, Option<String>) = conn
                .query_row(
                    "SELECT \"notnull\", dflt_value FROM pragma_table_info('gc_log') \
                     WHERE name = ?1",
                    [counter],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )
                .unwrap_or_else(|e| panic!("gc_log.{counter}: {e}"));
            assert_eq!(declared, (1, Some("0".to_owned())), "gc_log.{counter}");
        }
        // Unknown cost, absent end and absent response are representable; a
        // negative cost is not.
        for nullable in [
            "run_id",
            "workflow_run_id",
            "cost",
            "ended_at",
            "response_bytes",
            "response_xxh64",
        ] {
            assert_eq!(
                scalar_i64(
                    &conn,
                    &format!(
                        "SELECT \"notnull\" FROM pragma_table_info('model_calls') \
                         WHERE name = '{nullable}'"
                    )
                ),
                0,
                "model_calls.{nullable} must be nullable"
            );
        }
        let err = conn
            .execute_batch(
                "INSERT INTO model_calls (call_id, label, provider, model, endpoint, started_at, \
                 outcome, request_bytes, request_xxh64, cost) VALUES ('c', 'api', 'p', 'm', 'e', \
                 '1970-01-01T00:00:00.001Z', 'pending', 0, 'x', -1.0)",
            )
            .expect_err("a negative cost is refused at the storage layer");
        assert!(err.to_string().contains("CHECK"), "{err}");
    }

    /// A populated v9 file upgrades to v10 keeping every row and every value
    /// of every v9 table; each old `gc_log` pass reads zero model calls
    /// compacted or pruned, because none existed.
    #[test]
    fn a_v9_file_with_rows_upgrades_keeping_every_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let mut conn = file_conn(dir.path());
        seed_populated_v9(&conn);
        let tables = user_tables(&conn);
        assert_eq!(tables.len(), 6, "{tables:?}");
        let before: Vec<_> = tables
            .iter()
            .map(|table| {
                let columns = columns_of(&conn, table);
                let rows = rows_of(&conn, table, &columns);
                assert!(
                    !rows.is_empty(),
                    "{table} must hold a row for the check to range over"
                );
                (table.clone(), columns, rows)
            })
            .collect();

        migrate(&mut conn).expect("upgrade");

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), 10);
        for (table, columns, rows) in &before {
            assert_eq!(&rows_of(&conn, table, columns), rows, "{table} changed");
        }
        let passes = scalar_i64(&conn, "SELECT count(gc_id) FROM gc_log");
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT count(gc_id) FROM gc_log \
                 WHERE compacted_model_calls = 0 AND pruned_model_calls = 0"
            ),
            passes
        );
        assert_eq!(scalar_i64(&conn, "SELECT count(*) FROM model_calls"), 0);
        assert_eq!(
            scalar_i64(&conn, "SELECT count(*) FROM model_call_bodies"),
            0
        );
    }

    /// The v10 step's `ADD COLUMN` cannot replay, so a file rewound to 9 after
    /// the step landed re-enters through the guard and keeps its model calls.
    #[tokio::test]
    async fn replaying_the_v10_step_keeps_every_model_call() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = crate::AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .expect("open");
        db.begin_model_call(&model_call_start("kept", "r"))
            .await
            .expect("begin");
        drop(db);
        let mut conn = file_conn(dir.path());
        conn.execute_batch("PRAGMA user_version = 9")
            .expect("rewind");

        migrate(&mut conn).expect("replayed v10 step");

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version"), 10);
        assert_eq!(
            column::<String>(&conn, "SELECT call_id FROM model_call_bodies"),
            ["kept"]
        );
        assert_eq!(
            column::<String>(&conn, "SELECT call_id FROM model_calls"),
            ["kept"]
        );
    }

    /// A file a newer build stamped at v11 is refused, not read through v10
    /// columns, and left at v11.
    #[tokio::test]
    async fn a_file_at_v11_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        {
            let mut conn = file_conn(dir.path());
            migrate(&mut conn).expect("migrate");
            conn.execute_batch("PRAGMA user_version = 11")
                .expect("stamp a newer build's version");
        }
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let err = crate::AuditDb::open(&path, hylla_test_support::shipped_lock_policy())
            .await
            .err()
            .expect("a v11 file is refused");
        assert!(
            matches!(
                err,
                AuditError::UnsupportedSchemaVersion {
                    found: 11,
                    supported: 10
                }
            ),
            "{err:?}"
        );
        assert_eq!(
            scalar_i64(&file_conn(dir.path()), "PRAGMA user_version"),
            11
        );
    }
}
