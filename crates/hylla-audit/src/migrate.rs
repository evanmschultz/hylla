//! Versioned schema migrations driven by SQLite `PRAGMA user_version`.
//!
//! A fresh file opens at `user_version = 0`; [`migrate`] applies every step up
//! to [`SCHEMA_VERSION`] and stamps the new version. Re-opening an
//! already-current file is a no-op. A file whose version is *newer* than this
//! build fails loudly ([`AuditError::UnsupportedSchemaVersion`]) rather than
//! being read through stale column assumptions.
//!
//! Two versions today: v1 (all four tables) + v2 (adds the `pct` fraction CHECK
//! to `contributions`, [`DDL_V2`]). Each future change appends a `DDL_V{n}` step
//! keyed on the pre-step version in [`migrate`] and bumps [`SCHEMA_VERSION`];
//! every shipped `DDL_V*` block is FROZEN once released — later reshapes are new
//! steps, never edits to an old block.

use libsql::Connection;

use crate::AuditError;

/// The schema version this build produces. Bumped once per shipped migration.
pub const SCHEMA_VERSION: i64 = 2;

/// The v1 DDL (all four audit tables) applied as one `execute_batch`. The
/// `user_version` stamp is a SEPARATE `execute_batch` issued after the DDL —
/// they are NOT one atomic unit (each statement autocommits). Crash-recovery
/// rests on every `CREATE` being `IF NOT EXISTS` and the stamp landing only
/// after the DDL: a fresh open re-runs the idempotent DDL and re-stamps, never
/// reading half-built schema.
///
/// Column contract (SPEC §14.5 — FROZEN):
/// - `runs`: one finished agent run; `run_id` = caller-minted UUIDv7 PK;
///   `workflow_id`/`step_key`/`ended_ms` nullable; `usage_json` opaque JSON.
/// - `tool_calls`: the run's tool-call stream, composite PK `(run_id, seq)`;
///   `is_error` stored as `0`/`1` INTEGER; `result_digest` is a digest, never
///   the full payload; `result_bytes` accounts payload size.
/// - `contributions`: per-agent contribution % over a region anchor.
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

/// Reads the current `PRAGMA user_version` (0 on a fresh file).
async fn user_version(conn: &Connection) -> Result<i64, AuditError> {
    let mut rows = conn.query("PRAGMA user_version", ()).await?;
    let row = rows
        .next()
        .await?
        .ok_or_else(|| AuditError::CorruptRow("PRAGMA user_version returned no row".into()))?;
    Ok(row.get::<i64>(0)?)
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
    let current = user_version(conn).await?;
    if current > SCHEMA_VERSION {
        return Err(AuditError::UnsupportedSchemaVersion {
            found: current,
            supported: SCHEMA_VERSION,
        });
    }
    // Step-wise from the on-disk version to SCHEMA_VERSION. Every step is
    // crash-safe re-runnable and its `user_version` stamp lands only AFTER the
    // step's batch, so a crash mid-migration re-runs the same step whole on the
    // next open, never reading half-built schema. Two distinct mechanisms back
    // that: DDL_V1 relies on `CREATE ... IF NOT EXISTS` (autocommitting,
    // idempotent); DDL_V2 relies on its explicit `BEGIN`/`COMMIT` (a crash
    // mid-rebuild rolls back to intact v1, un-stamped).
    let mut v = current;
    while v < SCHEMA_VERSION {
        match v {
            0 => {
                conn.execute_batch(DDL_V1).await?;
            }
            1 => {
                conn.execute_batch(DDL_V2).await?;
            }
            // Unreachable while SCHEMA_VERSION == 2: every gap has a step above.
            other => {
                return Err(AuditError::CorruptRow(format!(
                    "no migration step from schema version {other}"
                )));
            }
        }
        v += 1;
        // `PRAGMA user_version = ?` rejects a bound parameter; `v` is a trusted
        // in-crate step counter, never user input.
        conn.execute_batch(&format!("PRAGMA user_version = {v}"))
            .await?;
    }
    Ok(())
}
