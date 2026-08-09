//! Versioned schema migrations driven by SQLite `PRAGMA user_version`.
//!
//! A fresh file opens at `user_version = 0`; [`migrate`] applies every step up
//! to [`SCHEMA_VERSION`] and stamps the new version. Re-opening an
//! already-current file is a no-op. A file whose version is *newer* than this
//! build fails loudly ([`AuditError::UnsupportedSchemaVersion`]) rather than
//! being read through stale column assumptions.
//!
//! Three versions today: v1 (all four tables) + v2 (adds the `pct` fraction CHECK
//! to `contributions`, [`DDL_V2`]) + v3 (adds `workflow_admissions`, the spawn
//! lineage record, [`DDL_V3`]). Each future change appends a `DDL_V{n}` step
//! keyed on the pre-step version in [`migrate`] and bumps [`SCHEMA_VERSION`];
//! every shipped `DDL_V*` block is FROZEN once released — later reshapes are new
//! steps, never edits to an old block.

use libsql::Connection;

use crate::AuditError;

/// The schema version this build produces. Bumped once per shipped migration.
pub const SCHEMA_VERSION: i64 = 3;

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

/// v3: `workflow_admissions` — the durable spawn-lineage record persisted BEFORE
/// a workflow's first spawn (SPEC §14.2.1). Without it, an agent that reaches a
/// workflow-start surface re-enters at depth 0 and recursion is structurally
/// undetectable; lineage on disk is what makes a DECLARED budget checkable
/// across a fresh child PROCESS.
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
///   that reached the trigger surface (§14.2.1 Primitive 1).
/// - `depth` = STORED lineage data. **No bound, maximum, or default is compiled
///   in** — HYLLA §1 hardcodes-nothing; the ceiling is DECLARED per definition
///   (`SpawnBudget`) and enforced at admission, never by this schema. `MAX_NESTING`
///   in the DAG-shape validator constrains ONE definition's graph, not recursion.
/// - `definition_ancestry` = JSON array of definition ids, appended EXACTLY ONCE
///   per workflow admission. `json_valid` CHECK rejects malformed text at the
///   storage layer so a reader never has to trust the column's shape.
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
            2 => {
                // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
                conn.execute_batch(DDL_V3).await?;
            }
            // Unreachable while SCHEMA_VERSION == 3: every gap has a step above.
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

    /// A fresh file lands on the current schema, and the new lineage table is
    /// real (queryable), not merely stamped.
    #[tokio::test]
    async fn fresh_file_opens_at_user_version_3_with_workflow_admissions() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        migrate(&conn).await.expect("migrate");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version").await, 3);
        assert_eq!(
            scalar_i64(&conn, "SELECT count(*) FROM workflow_admissions").await,
            0
        );
    }

    /// The v2 -> v3 upgrade is ADDITIVE: a real v2 file's existing `runs` rows
    /// survive byte-identical. A migration that reshapes data silently is the
    /// failure this locks out.
    #[tokio::test]
    async fn real_v2_file_upgrades_to_3_preserving_runs_rows() {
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

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version").await, 3);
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

    /// Shipped DDL blocks are FROZEN: editing one diverges existing installs
    /// (which never re-run it) from fresh ones. Byte length is the mechanical
    /// tripwire; reshapes belong in a NEW `DDL_V{n}` step.
    #[test]
    fn shipped_ddl_v1_v2_bytes_are_frozen() {
        assert_eq!(DDL_V1.len(), 1283);
        assert_eq!(DDL_V2.len(), 529);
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
        // Un-stamp to force the v3 step to re-execute against its own table.
        conn.execute_batch("PRAGMA user_version = 2")
            .await
            .expect("rewind");
        migrate(&conn).await.expect("replayed v3 step");
        assert_eq!(scalar_i64(&conn, "PRAGMA user_version").await, 3);
    }

    /// `depth` is STORED DATA with NO compiled-in ceiling (HYLLA §1), and
    /// `definition_ancestry` is CHECK-gated JSON so a reader never trusts shape.
    #[tokio::test]
    async fn depth_is_unbounded_data_and_ancestry_must_be_valid_json() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = file_conn(dir.path()).await;
        migrate(&conn).await.expect("migrate");
        conn.execute_batch(
            "INSERT INTO workflow_admissions VALUES ('w1','w0',NULL,NULL,4096,'[\"d\"]','h',7)",
        )
        .await
        .expect("deep lineage is accepted, not capped");
        assert_eq!(
            scalar_i64(&conn, "SELECT depth FROM workflow_admissions").await,
            4096
        );
        conn.execute_batch(
            "INSERT INTO workflow_admissions VALUES ('w2','w0',NULL,NULL,1,'not-json','h',7)",
        )
        .await
        .expect_err("malformed ancestry rejected at the storage layer");
    }
}
