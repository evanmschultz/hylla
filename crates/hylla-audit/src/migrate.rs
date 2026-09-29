//! Versioned schema migrations driven by SQLite `PRAGMA user_version`.
//!
//! A fresh file opens at `user_version = 0`; [`migrate`] applies every step up
//! to [`SCHEMA_VERSION`] and stamps the new version. Re-opening an
//! already-current file is a no-op. A file whose version is *newer* than this
//! build fails loudly ([`AuditError::UnsupportedSchemaVersion`]) rather than
//! being read through stale column assumptions.
//!
//! Seven versions today: v1 (all four tables) + v2 (adds the `pct` fraction CHECK
//! to `contributions`, [`DDL_V2`]) + v3 (adds `workflow_admissions`, the spawn
//! lineage record, [`DDL_V3`]) + v4 (pins each admission's graph scope,
//! [`DDL_V4`]) + v5 (records the deny declaration a run applied, [`DDL_V5`]) +
//! v6 (a `uuid` on every row of every table, [`DDL_V6`]) + v7 (why a failed run
//! stopped, [`DDL_V7`]) + v8 (each finished workflow run's audit report,
//! [`DDL_V8`]).
//! Each future change appends a `DDL_V{n}` step
//! keyed on the pre-step version in [`migrate`] and bumps [`SCHEMA_VERSION`];
//! every shipped `DDL_V*` block is FROZEN once released — later reshapes are new
//! steps, never edits to an old block.

use libsql::{Connection, TransactionBehavior};

use crate::{AuditError, error::SealDriverError};

/// The schema version this build produces. Bumped once per shipped migration.
pub const SCHEMA_VERSION: i64 = 8;

/// The v1 DDL (all four audit tables) applied as one `execute_batch`. [`migrate`]
/// runs it and its `user_version` stamp in one transaction; every `CREATE` is
/// also `IF NOT EXISTS`, so a file an older build left half-built still opens.
///
/// Column contract (the durable audit store, SPEC section M INV-213 — FROZEN):
/// - `runs`: one finished agent run; `run_id` = caller-minted UUIDv7 PK;
///   `workflow_id`/`step_key`/`ended_ms` nullable; `usage_json` opaque JSON.
/// - `tool_calls`: the run's tool-call stream, composite PK `(run_id, seq)`;
///   `is_error` stored as `0`/`1` INTEGER; `result_digest` is a digest, never
///   the full payload; `result_bytes` accounts payload size.
/// - `contributions`: per-agent share of a region anchor, `pct` a FRACTION in
///   the closed range `[0.0, 1.0]` (the CHECK added by [`DDL_V2`]), never a
///   percent — see [`crate::Contribution::pct`].
/// - `gc_log`: one row per [`crate::AuditDb::gc`] pass — the durable NO-SILENT-
///   CAP journal of what retention pruned.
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
/// `docs/MVP_DECISIONS_LOG.md`
/// DL-171 rules the fail-closed typed rejection and DEFERS the cross-process
/// budget accounting — this table is lineage storage, not that ledger.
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
///   and no default** — HYLLA §1 hardcodes-nothing; a RECURSION ceiling would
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
/// `ArtifactRef`'s mandatory-non-empty contract (HYLLA §1) — emptiness is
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
/// choice rather than an accident. `docs/MVP_DECISIONS_LOG.md` DL-304 (a).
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

/// A random RFC 4122 v4 UUID as lowercase hyphenated text, evaluated per row.
/// SQL-side so every insert path — including a raw writer that never names the
/// column — gets one without this crate taking a `uuid` dependency. The variant
/// nibble uses `random() & 3` rather than `abs(random()) % 4`: `abs` raises an
/// integer-overflow error on `i64::MIN`, which would fail an insert at random.
macro_rules! uuid_v4_default {
    () => {
        "DEFAULT (lower(hex(randomblob(4))) || '-' || lower(hex(randomblob(2))) || '-4' || \
         substr(lower(hex(randomblob(2))), 2) || '-' || substr('89ab', 1 + (random() & 3), 1) || \
         substr(lower(hex(randomblob(2))), 2) || '-' || lower(hex(randomblob(6))))"
    };
}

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

/// Reads the current `PRAGMA user_version` (0 on a fresh file).
async fn user_version(conn: &Connection) -> Result<i64, AuditError> {
    let mut rows = conn.query("PRAGMA user_version", ()).await.seal()?;
    let row = rows
        .next()
        .await
        .seal()?
        .ok_or_else(|| AuditError::CorruptRow("PRAGMA user_version returned no row".into()))?;
    row.get::<i64>(0).seal()
}

/// Whether [`DDL_V5`] has already landed on this file.
async fn v5_column_present(conn: &Connection) -> Result<bool, AuditError> {
    column_present(conn, V5_COLUMN_PRESENT).await
}

/// Whether the column a `pragma_table_info` count query names is present.
async fn column_present(conn: &Connection, query: &str) -> Result<bool, AuditError> {
    let mut rows = conn.query(query, ()).await.seal()?;
    let row = rows
        .next()
        .await
        .seal()?
        .ok_or_else(|| AuditError::CorruptRow("pragma_table_info returned no row".into()))?;
    Ok(row.get::<i64>(0).seal()? > 0)
}

/// Whether [`DDL_V6`] has already landed: `false` when no table carries `uuid`,
/// `true` when all do. A partial set cannot come from the one-transaction step,
/// so it is refused rather than guessed at.
async fn v6_uuid_tables(conn: &Connection) -> Result<bool, AuditError> {
    let mut rows = conn.query(V6_UUID_TABLES, ()).await.seal()?;
    let row = rows
        .next()
        .await
        .seal()?
        .ok_or_else(|| AuditError::CorruptRow("pragma_table_info returned no row".into()))?;
    let present = row.get::<i64>(0).seal()?;
    match usize::try_from(present) {
        Ok(0) => Ok(false),
        Ok(n) if n == V6_TABLES.len() => Ok(true),
        _ => Err(AuditError::CorruptRow(format!(
            "{present} of {} audit tables {V6_TABLES:?} carry a uuid column; \
             the v6 step writes all or none",
            V6_TABLES.len()
        ))),
    }
}

/// Migrates the connection's database up to [`SCHEMA_VERSION`].
///
/// Idempotent: a file already at the target version returns `Ok` untouched. A
/// file at a version this build does not know is refused with
/// [`AuditError::UnsupportedSchemaVersion`].
///
/// # Errors
/// Driver failures, or a `user_version` above [`SCHEMA_VERSION`].
pub(crate) async fn migrate(conn: &Connection) -> Result<(), AuditError> {
    // Several processes open one audit.db at once. Each step therefore reads
    // the version, runs, and stamps under ONE write lock: a process that read
    // an old version outside the lock would replay a rebuild over a newer
    // schema and stamp the file backwards.
    loop {
        let tx = conn
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .seal()?;
        let v = user_version(&tx).await?;
        if v > SCHEMA_VERSION {
            return Err(AuditError::UnsupportedSchemaVersion {
                found: v,
                supported: SCHEMA_VERSION,
            });
        }
        if v == SCHEMA_VERSION {
            tx.commit().await.seal()?;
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
            4 if v5_column_present(&tx).await? => "",
            4 => DDL_V5,
            // A replayed rebuild would re-mint every uuid, so the guard is what
            // keeps an existing row's id stable.
            5 if v6_uuid_tables(&tx).await? => "",
            5 => in_open_tx(DDL_V6)?,
            6 if column_present(&tx, V7_COLUMN_PRESENT).await? => "",
            6 => DDL_V7,
            7 if column_present(&tx, V8_COLUMN_PRESENT).await? => DDL_V8_TABLE,
            7 => DDL_V8,
            // Unreachable while SCHEMA_VERSION == 8: every gap has a step above.
            other => {
                return Err(AuditError::CorruptRow(format!(
                    "no migration step from schema version {other}"
                )));
            }
        };
        tx.execute_batch(step).await.seal()?;
        // `PRAGMA user_version = ?` rejects a bound parameter; the value is a
        // trusted in-crate step counter, never user input.
        tx.execute_batch(&format!("PRAGMA user_version = {}", v + 1))
            .await
            .seal()?;
        tx.commit().await.seal()?;
    }
}

/// A frozen step's statements without its own `BEGIN`/`COMMIT`, for running
/// inside the step transaction [`migrate`] already holds; a nested `BEGIN` is
/// a driver error.
fn in_open_tx(ddl: &'static str) -> Result<&'static str, AuditError> {
    ddl.trim()
        .strip_prefix("BEGIN;")
        .and_then(|body| body.strip_suffix("COMMIT;"))
        .ok_or_else(|| {
            AuditError::CorruptRow("a rebuild step is not one BEGIN/COMMIT block".to_owned())
        })
}

/// FILE-BACKED only. An in-memory database cannot observe a real pre-existing
/// on-disk file, so a migration suite run on `:memory:` proves nothing about the
/// upgrade path it claims to lock.
#[cfg(test)]
mod tests {
    use super::*;
    use libsql::Builder;

    /// Opens a real file db at `dir/audit.db`, returning a live connection.
    async fn file_conn(dir: &std::path::Path) -> Connection {
        let db = Builder::new_local(dir.join("audit.db"))
            .build()
            .await
            .expect("build file db");
        db.connect().expect("connect")
    }

    async fn scalar_i64(conn: &Connection, sql: &str) -> i64 {
        let mut rows = conn.query(sql, ()).await.expect("query");
        let row = rows.next().await.expect("rows").expect("one row");
        row.get::<i64>(0).expect("i64")
    }

    /// Seeds a real v3 file (schema + stamp) so the v3 -> v4 step is exercised
    /// against the shape that actually shipped, never a hand-modelled one.
    async fn seed_v3(conn: &Connection) {
        conn.execute_batch(DDL_V1).await.expect("v1");
        conn.execute_batch(DDL_V2).await.expect("v2");
        conn.execute_batch(DDL_V3).await.expect("v3");
        conn.execute_batch("PRAGMA user_version = 3")
            .await
            .expect("stamp");
    }

    /// Seeds a real v4 file (schema + stamp) so the v4 -> v5 step is exercised
    /// against the shape that actually shipped, never a hand-modelled one.
    async fn seed_v4(conn: &Connection) {
        seed_v3(conn).await;
        conn.execute_batch(DDL_V4).await.expect("v4");
        conn.execute_batch("PRAGMA user_version = 4")
            .await
            .expect("stamp");
    }

    /// A fresh file lands on the current schema, and the new lineage table is
    /// real (queryable), not merely stamped.
    #[tokio::test]
    async fn fresh_file_opens_at_current_version_with_workflow_admissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        migrate(&conn).await.expect("migrate");
        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT count(*) FROM workflow_admissions").await,
            0
        );
    }

    /// The three scope columns exist and are declared NOT NULL. A column that
    /// could be absent would leave admission nothing to decide against; the
    /// declaration itself is the invariant — read off `table_info`, not
    /// inferred from an INSERT. What admit compares and on which arm:
    /// crates/hylla-runtime/src/admission.rs, `admit`'s docstring.
    #[tokio::test]
    async fn v4_scope_columns_exist_and_are_declared_not_null() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        migrate(&conn).await.expect("migrate");
        for column in ["artifact_id", "branch", "snapshot"] {
            let notnull = scalar_i64(
                &conn,
                &format!(
                    "SELECT \"notnull\" FROM pragma_table_info('workflow_admissions') \
                     WHERE name = '{column}'"
                ),
            )
            .await;
            assert_eq!(notnull, 1, "{column} must be NOT NULL");
        }
    }

    /// The DATABASE refuses a scope-less admission — not a Rust-side check that a
    /// raw writer could route around.
    #[tokio::test]
    async fn insert_omitting_any_scope_column_is_refused() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        migrate(&conn).await.expect("migrate");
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
                 depth, definition_ancestry, capability_hash, created_ms, {}) \
                 VALUES ('w-{omitted}','w-{omitted}',0,'[]','h',1,{})",
                names.join(", "),
                values.join(", ")
            ))
            .await
            .expect_err("a row missing a scope column is not a scoped capability");
        }
        assert_eq!(
            scalar_i64(&conn, "SELECT count(*) FROM workflow_admissions").await,
            0
        );
    }

    /// A migration that read the version while a rival was mid-step must not
    /// replay that step over the rival's result. The rival holds the write lock
    /// through its v4 step and a scoped row; replaying v4 over it would copy the
    /// row without its scope and fail, or stamp the file backwards.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn a_migration_waits_for_a_rivals_step_instead_of_replaying_it() {
        let dir = tempfile::tempdir().expect("tempdir");
        let rival = file_conn(dir.path()).await;
        seed_v3(&rival).await;
        rival
            .execute_batch("PRAGMA busy_timeout = 30000")
            .await
            .expect("rival busy timeout");
        let tx = rival
            .transaction_with_behavior(TransactionBehavior::Immediate)
            .await
            .expect("rival lock");
        tx.execute_batch(in_open_tx(DDL_V4).expect("v4 body"))
            .await
            .expect("rival v4");
        tx.execute_batch(
            "INSERT INTO workflow_admissions VALUES \
             ('w1','w1',NULL,NULL,0,'[\"d\"]','h',9,'art','main',7); \
             PRAGMA user_version = 4;",
        )
        .await
        .expect("rival row and stamp");

        let late = file_conn(dir.path()).await;
        late.execute_batch("PRAGMA busy_timeout = 30000")
            .await
            .expect("busy timeout");
        let migrating = tokio::spawn(async move { migrate(&late).await });
        // Long enough for the late migration to read the version, if it reads
        // outside the lock.
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
        tx.commit().await.expect("rival commit");

        migrating
            .await
            .expect("task")
            .expect("the late migration resumes after the rival's step");
        assert_eq!(
            scalar_i64(&rival, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
        assert_eq!(
            scalar_i64(
                &rival,
                "SELECT count(*) FROM workflow_admissions WHERE artifact_id = 'art'"
            )
            .await,
            1,
            "the rival's scoped row survives"
        );
    }

    /// A v3 admission carries no scope and none can be invented, so the step
    /// REFUSES rather than backfilling authority nobody granted — and the v3 row
    /// survives the rollback intact.
    #[tokio::test]
    async fn pre_v4_admission_row_refuses_to_migrate_and_survives() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        seed_v3(&conn).await;
        conn.execute_batch(
            "INSERT INTO workflow_admissions VALUES ('w1','w1',NULL,NULL,0,'[\"d\"]','h',9)",
        )
        .await
        .expect("seed v3 admission");

        migrate(&conn)
            .await
            .expect_err("scope-less row cannot migrate");

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version").await, 3);
        assert_eq!(
            scalar_i64(&conn, "SELECT count(*) FROM workflow_admissions").await,
            1
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT count(*) FROM pragma_table_info('workflow_admissions')"
            )
            .await,
            8
        );
    }

    /// An EMPTY v3 admissions table upgrades cleanly: the refusal is about rows
    /// that cannot be scoped, never about the step itself.
    #[tokio::test]
    async fn empty_v3_admissions_table_upgrades_past_4() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        seed_v3(&conn).await;
        migrate(&conn).await.expect("upgrade");
        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
    }

    /// A staged v4 file carrying a real `runs` row upgrades, the row survives,
    /// and its deny declaration reads NULL. NULL is the point: a row written
    /// before the column existed applied no declaration, and a value here would
    /// describe a policy that run never ran — collapsing EMPTY (a recorded
    /// full-shell choice) into ABSENT.
    #[tokio::test]
    async fn staged_v4_run_row_survives_and_its_deny_declaration_reads_null() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        seed_v4(&conn).await;
        conn.execute_batch(
            "INSERT INTO runs VALUES ('r1','wf','a','agent','s','claude','opus',1,2,'ok','{}','xh')",
        )
        .await
        .expect("seed run");

        migrate(&conn).await.expect("upgrade");

        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
        let mut rows = conn
            .query("SELECT run_id, applied_deny_json FROM runs", ())
            .await
            .expect("read back");
        let row = rows.next().await.expect("rows").expect("seeded row");
        assert_eq!(row.get::<String>(0).expect("run_id"), "r1");
        assert_eq!(
            row.get::<Option<String>>(1).expect("declaration column"),
            None,
            "a pre-v5 row applied no declaration; any value here is fabricated"
        );
        assert!(rows.next().await.expect("drain").is_none());
    }

    /// The column carries no SQL default, so nothing can backfill a policy onto
    /// rows that never applied one — read off `table_info`, not inferred from an
    /// INSERT.
    #[tokio::test]
    async fn deny_declaration_column_is_nullable_with_no_default() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        migrate(&conn).await.expect("migrate");
        let mut rows = conn
            .query(
                "SELECT \"notnull\", dflt_value FROM pragma_table_info('runs') \
                 WHERE name = 'applied_deny_json'",
                (),
            )
            .await
            .expect("table_info");
        let row = rows.next().await.expect("rows").expect("the column exists");
        assert_eq!(row.get::<i64>(0).expect("notnull"), 0);
        assert_eq!(row.get::<Option<String>>(1).expect("dflt_value"), None);
    }

    /// GUARD: `ADD COLUMN` has no `IF NOT EXISTS`, so replaying the v5 step over
    /// a file that already carries the column must re-enter cleanly — the exact
    /// state a crash between the step and its stamp leaves.
    #[tokio::test]
    async fn replaying_the_v5_step_over_a_migrated_file_re_enters_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        migrate(&conn).await.expect("migrate");
        conn.execute_batch(
            "INSERT INTO runs (run_id, agent_id, run_kind, harness, model, started_ms, \
             outcome, usage_json, transcript_xxh64, applied_deny_json) \
             VALUES ('r1','a','agent','claude','opus',1,'ok','{}','xh','[]')",
        )
        .await
        .expect("seed run");
        conn.execute_batch("PRAGMA user_version = 4")
            .await
            .expect("rewind");

        migrate(&conn).await.expect("replayed v5 step");

        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
        let mut rows = conn
            .query("SELECT applied_deny_json FROM runs", ())
            .await
            .expect("read back");
        let row = rows.next().await.expect("rows").expect("seeded row");
        assert_eq!(
            row.get::<Option<String>>(0).expect("declaration column"),
            Some("[]".to_string())
        );
    }

    /// A real v2 file's existing `runs` rows survive byte-identical across every
    /// later step. A migration that reshapes unrelated data silently is the
    /// failure this locks out.
    #[tokio::test]
    async fn real_v2_file_upgrades_preserving_runs_rows() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        conn.execute_batch(DDL_V1).await.expect("v1");
        conn.execute_batch(DDL_V2).await.expect("v2");
        conn.execute_batch("PRAGMA user_version = 2")
            .await
            .expect("stamp");
        conn.execute_batch(
            "INSERT INTO runs VALUES ('r1','wf','a','agent','s','claude','opus',1,2,'ok','{}','xh')",
        )
        .await
        .expect("seed run");

        migrate(&conn).await.expect("upgrade");

        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
        let mut rows = conn
            .query("SELECT * FROM runs", ())
            .await
            .expect("read back");
        let row = rows.next().await.expect("rows").expect("seeded row");
        assert_eq!(row.get::<String>(0).expect("run_id"), "r1");
        assert_eq!(row.get::<String>(10).expect("usage_json"), "{}");
        assert_eq!(row.get::<String>(11).expect("xxh"), "xh");
        assert!(rows.next().await.expect("drain").is_none());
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
    #[tokio::test]
    async fn migrate_twice_on_the_same_file_succeeds() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        migrate(&conn).await.expect("first");
        migrate(&conn).await.expect("second");
        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );

        // Un-stamp a v5-shaped file to force v3 onward to re-execute against
        // their own tables. A v6 file cannot sit at stamp 2 — the v6 rebuild
        // commits only after stamp 5 — so the rewind starts from v5's shape;
        // the v6 replay is `replaying_the_v6_step_keeps_every_existing_uuid`.
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        seed_v5(&conn).await;
        conn.execute_batch("PRAGMA user_version = 2")
            .await
            .expect("rewind");
        migrate(&conn).await.expect("replayed v3 onward");
        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
    }

    /// The `depth` column stores 4096 unchanged — the DDL declares no ceiling
    /// below it (HYLLA §1) — and `definition_ancestry` is CHECK-gated JSON, so a
    /// reader never trusts that column's shape.
    #[tokio::test]
    async fn depth_is_unbounded_data_and_ancestry_must_be_valid_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        migrate(&conn).await.expect("migrate");
        let columns = "workflow_run_id, root_workflow_run_id, parent_workflow_run_id, \
                       parent_agent_run_id, depth, definition_ancestry, capability_hash, \
                       created_ms, artifact_id, branch, snapshot";
        conn.execute_batch(&format!(
            "INSERT INTO workflow_admissions ({columns}) \
             VALUES ('w1','w0',NULL,NULL,4096,'[\"d\"]','h',7,'art','main',1)"
        ))
        .await
        .expect("deep lineage is accepted, not capped");
        assert_eq!(
            scalar_i64(&conn, "SELECT depth FROM workflow_admissions").await,
            4096
        );
        conn.execute_batch(&format!(
            "INSERT INTO workflow_admissions ({columns}) \
             VALUES ('w2','w0',NULL,NULL,1,'not-json','h',7,'art','main',1)"
        ))
        .await
        .expect_err("malformed ancestry rejected at the storage layer");
    }

    /// Seeds a real v5 file (schema + stamp): the last shape shipped without uuids.
    async fn seed_v5(conn: &Connection) {
        seed_v4(conn).await;
        conn.execute_batch(DDL_V5).await.expect("v5");
        conn.execute_batch("PRAGMA user_version = 5")
            .await
            .expect("stamp");
    }

    /// One row in every v5 table, written the way a v5 build wrote them.
    async fn populate_v5(conn: &Connection) {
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
        .await
        .expect("populate v5");
    }

    /// Every user table in `sqlite_master` — read off the file, never a list kept
    /// here, so a table added later is covered the moment it exists.
    async fn user_tables(conn: &Connection) -> Vec<String> {
        let mut rows = conn
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' \
                 AND name NOT LIKE 'sqlite_%' ORDER BY name",
                (),
            )
            .await
            .expect("sqlite_master");
        let mut tables = Vec::new();
        while let Some(row) = rows.next().await.expect("row") {
            tables.push(row.get::<String>(0).expect("name"));
        }
        tables
    }

    /// `(table, uuid)` for every row of every user table, in rowid order.
    async fn every_uuid(conn: &Connection) -> Vec<(String, Option<String>)> {
        let mut out = Vec::new();
        for table in user_tables(conn).await {
            let mut rows = conn
                .query(&format!("SELECT uuid FROM {table} ORDER BY rowid"), ())
                .await
                .unwrap_or_else(|e| panic!("{table} has no readable uuid column: {e}"));
            while let Some(row) = rows.next().await.expect("row") {
                out.push((table.clone(), row.get::<Option<String>>(0).expect("uuid")));
            }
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

    /// The DL-321 observable: every table declares `uuid NOT NULL UNIQUE`, and
    /// every row holds a distinct, v4-shaped value. Every table must hold a row,
    /// or an empty table would pass without a single uuid being read.
    async fn assert_every_row_carries_a_unique_uuid(conn: &Connection) {
        let tables = user_tables(conn).await;
        assert!(!tables.is_empty(), "no tables enumerated");
        for table in &tables {
            let notnull = scalar_i64(
                conn,
                &format!(
                    "SELECT \"notnull\" FROM pragma_table_info('{table}') WHERE name = 'uuid'"
                ),
            )
            .await;
            assert_eq!(notnull, 1, "{table}.uuid must be declared NOT NULL");
            let unique_indexes = scalar_i64(
                conn,
                &format!(
                    "SELECT count(*) FROM pragma_index_list('{table}') AS il \
                     JOIN pragma_index_info(il.name) AS ii \
                     WHERE il.\"unique\" = 1 AND ii.name = 'uuid' \
                     AND (SELECT count(*) FROM pragma_index_info(il.name)) = 1"
                ),
            )
            .await;
            assert_eq!(unique_indexes, 1, "{table}.uuid must be declared UNIQUE");
        }
        let all = every_uuid(conn).await;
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
    }

    /// A fresh file: every row written through every production insert path
    /// carries a distinct uuid the writer never supplied.
    #[tokio::test]
    async fn fresh_file_rows_from_every_insert_path_carry_unique_uuids() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = crate::AuditDb::open(&path).await.expect("open");
        write_through_every_insert_path(&db, "fresh").await;
        let conn = file_conn(dir.path()).await;
        assert_eq!(
            user_tables(&conn).await,
            [
                "contributions",
                "gc_log",
                "runs",
                "tool_calls",
                "workflow_admissions",
                "workflow_audits"
            ]
        );
        assert_every_row_carries_a_unique_uuid(&conn).await;
    }

    /// A populated v5 file opened through the real open path: every pre-existing
    /// row is backfilled with a distinct uuid, every row survives, and rows
    /// written afterwards get their own.
    #[tokio::test]
    async fn populated_v5_file_upgrades_with_a_unique_uuid_on_every_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        {
            let conn = file_conn(dir.path()).await;
            seed_v5(&conn).await;
            populate_v5(&conn).await;
        }
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("audit.db")).expect("utf8 path");
        let db = crate::AuditDb::open(&path).await.expect("open upgrades");
        let conn = file_conn(dir.path()).await;
        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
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
        assert_every_row_carries_a_unique_uuid(&conn).await;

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
            assert_eq!(scalar_i64(&conn, sql).await, expected, "{sql}");
        }
        // Upgraded constraints still bind.
        conn.execute_batch(
            "INSERT INTO contributions (run_id, region_anchor_xxh64, agent_id, pct) \
             VALUES ('x','h','a',2.0)",
        )
        .await
        .expect_err("pct CHECK survives the rebuild");
        conn.execute_batch(
            "INSERT INTO tool_calls (run_id, seq, ts_ms, tool_name, args_json, \
             result_digest, result_bytes, is_error) VALUES ('old-r1',1,1,'t','{}','d',1,0)",
        )
        .await
        .expect_err("tool_calls primary key survives the rebuild");

        write_through_every_insert_path(&db, "after").await;
        assert_every_row_carries_a_unique_uuid(&conn).await;
    }

    /// A crash between the v6 rebuild and its stamp re-enters step 5. The guard
    /// must skip the rebuild, or every row would silently get a new identity.
    #[tokio::test]
    async fn replaying_the_v6_step_keeps_every_existing_uuid() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        seed_v5(&conn).await;
        populate_v5(&conn).await;
        migrate(&conn).await.expect("upgrade");
        let before = every_uuid(&conn).await;
        conn.execute_batch("PRAGMA user_version = 5")
            .await
            .expect("rewind");

        migrate(&conn).await.expect("replayed v6 step");

        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
        assert_eq!(every_uuid(&conn).await, before);
    }

    /// A v6 file gains `failure_detail` with its old rows reading NULL (they recorded no reason),
    /// and a crash between the v7 step and its stamp re-enters cleanly.
    #[tokio::test]
    async fn a_v6_file_gains_failure_detail_and_the_step_replays_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        seed_v5(&conn).await;
        populate_v5(&conn).await;
        conn.execute_batch(in_open_tx(DDL_V6).expect("v6 body"))
            .await
            .expect("v6");
        conn.execute_batch("PRAGMA user_version = 6")
            .await
            .expect("stamp");
        let runs = scalar_i64(&conn, "SELECT count(run_id) FROM runs").await;
        assert!(runs > 0, "the upgrade must range over real rows");

        migrate(&conn).await.expect("upgrade");
        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT count(run_id) FROM runs WHERE failure_detail IS NULL"
            )
            .await,
            runs
        );

        conn.execute_batch("PRAGMA user_version = 6")
            .await
            .expect("rewind");
        migrate(&conn).await.expect("replayed v7 step");
        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
    }

    /// A v7 file gains the two `runs` columns, NULL on its old rows, and
    /// `workflow_audits`; a crash between the v8 step and its stamp re-enters
    /// without losing a report already written.
    #[tokio::test]
    async fn a_v7_file_gains_workflow_audits_and_the_step_replays_cleanly() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        seed_v5(&conn).await;
        populate_v5(&conn).await;
        conn.execute_batch(in_open_tx(DDL_V6).expect("v6 body"))
            .await
            .expect("v6");
        conn.execute_batch(DDL_V7).await.expect("v7");
        conn.execute_batch("PRAGMA user_version = 7")
            .await
            .expect("stamp");
        let runs = scalar_i64(&conn, "SELECT count(run_id) FROM runs").await;
        assert!(runs > 0, "the upgrade must range over real rows");
        assert!(
            !user_tables(&conn)
                .await
                .contains(&"workflow_audits".to_owned())
        );

        migrate(&conn).await.expect("upgrade");
        assert_eq!(
            scalar_i64(&conn, "PRAGMA user_version").await,
            SCHEMA_VERSION
        );
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT count(run_id) FROM runs \
                 WHERE workflow_run_id IS NULL AND output_bytes IS NULL"
            )
            .await,
            runs,
            "a run written before v8 recorded neither, and says so"
        );
        let passes = scalar_i64(&conn, "SELECT count(gc_id) FROM gc_log").await;
        assert!(passes > 0, "the upgrade must range over a journaled pass");
        assert_eq!(
            scalar_i64(
                &conn,
                "SELECT count(gc_id) FROM gc_log WHERE pruned_workflow_audits = 0"
            )
            .await,
            passes,
            "a pass journaled before v8 removed no report, because none existed"
        );
        conn.execute_batch(
            "INSERT INTO workflow_audits (workflow_run_id, workflow_id, created_ms, report_json) \
             VALUES ('wf-run', 'wf', 1, '{}')",
        )
        .await
        .expect("the new table takes a report");
        conn.execute_batch(
            "INSERT INTO workflow_audits (workflow_run_id, workflow_id, created_ms, report_json) \
             VALUES ('wf-bad', 'wf', 1, 'not json')",
        )
        .await
        .expect_err("the report column holds JSON only");

        conn.execute_batch("PRAGMA user_version = 7")
            .await
            .expect("rewind");
        migrate(&conn).await.expect("replayed v8 step");
        assert_eq!(
            scalar_i64(&conn, "SELECT count(workflow_run_id) FROM workflow_audits").await,
            1,
            "a replayed step keeps the report already written"
        );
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
        let db = crate::AuditDb::open(&path).await.expect("open");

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

        let conn = file_conn(dir.path()).await;
        assert_every_row_carries_a_unique_uuid(&conn).await;
        // Distinctness over an empty table is vacuous; every writer's rows must
        // actually be on disk for the assertion above to have ranged over them.
        assert_eq!(
            scalar_i64(&conn, "SELECT count(run_id) FROM runs").await,
            (WRITERS * 3) as i64
        );
        assert_eq!(
            scalar_i64(&conn, "SELECT count(gc_id) FROM gc_log").await,
            WRITERS as i64
        );
    }

    /// Some tables carrying `uuid` and others not cannot come from the
    /// one-transaction step, so the migration refuses instead of guessing.
    #[tokio::test]
    async fn a_partial_uuid_column_set_refuses_to_migrate() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        seed_v5(&conn).await;
        conn.execute_batch("ALTER TABLE gc_log ADD COLUMN uuid TEXT")
            .await
            .expect("partial column");

        let err = migrate(&conn).await.expect_err("partial set is corruption");

        assert!(
            matches!(err, AuditError::CorruptRow(ref m) if m.contains("1 of 5")),
            "got {err:?}"
        );
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version").await, 5);
    }
}
