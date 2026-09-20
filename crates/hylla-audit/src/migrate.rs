//! Versioned schema migrations driven by SQLite `PRAGMA user_version`.
//!
//! A fresh file opens at `user_version = 0`; [`migrate`] applies every step up
//! to [`SCHEMA_VERSION`] and stamps the new version. Re-opening an
//! already-current file is a no-op. A file whose version is *newer* than this
//! build fails loudly ([`AuditError::UnsupportedSchemaVersion`]) rather than
//! being read through stale column assumptions.
//!
//! Five versions today: v1 (all four tables) + v2 (adds the `pct` fraction CHECK
//! to `contributions`, [`DDL_V2`]) + v3 (adds `workflow_admissions`, the spawn
//! lineage record, [`DDL_V3`]) + v4 (pins each admission's graph scope,
//! [`DDL_V4`]) + v5 (records the deny declaration a run applied, [`DDL_V5`]).
//! Each future change appends a `DDL_V{n}` step
//! keyed on the pre-step version in [`migrate`] and bumps [`SCHEMA_VERSION`];
//! every shipped `DDL_V*` block is FROZEN once released — later reshapes are new
//! steps, never edits to an old block.

use libsql::Connection;

use crate::{AuditError, error::SealDriverError};

/// The schema version this build produces. Bumped once per shipped migration.
pub const SCHEMA_VERSION: i64 = 5;

/// The v1 DDL (all four audit tables) applied as one `execute_batch`. The
/// `user_version` stamp is a SEPARATE `execute_batch` issued after the DDL —
/// they are NOT one atomic unit (each statement autocommits). Crash-recovery
/// rests on every `CREATE` being `IF NOT EXISTS` and the stamp landing only
/// after the DDL: a fresh open re-runs the idempotent DDL and re-stamps, never
/// reading half-built schema.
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
    let mut rows = conn.query(V5_COLUMN_PRESENT, ()).await.seal()?;
    let row = rows
        .next()
        .await
        .seal()?
        .ok_or_else(|| AuditError::CorruptRow("pragma_table_info returned no row".into()))?;
    Ok(row.get::<i64>(0).seal()? > 0)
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
                conn.execute_batch(DDL_V1).await.seal()?;
            }
            1 => {
                conn.execute_batch(DDL_V2).await.seal()?;
            }
            2 => {
                // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
                conn.execute_batch(DDL_V3).await.seal()?;
            }
            3 => {
                conn.execute_batch(DDL_V4).await.seal()?;
            }
            4 => {
                // ADD COLUMN cannot say IF NOT EXISTS, so the guard replaces the
                // self-idempotence the other additive steps get from their SQL.
                if !v5_column_present(conn).await? {
                    conn.execute_batch(DDL_V5).await.seal()?;
                }
            }
            // Unreachable while SCHEMA_VERSION == 5: every gap has a step above.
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
            .await
            .seal()?;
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

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version").await, 5);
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

        assert_eq!(scalar_i64(&conn, "PRAGMA user_version").await, 5);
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
        // Un-stamp to force every later step to re-execute against its own
        // tables — the exact state a crash between a step and its stamp leaves.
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
        conn.execute_batch(
            "INSERT INTO workflow_admissions \
             VALUES ('w1','w0',NULL,NULL,4096,'[\"d\"]','h',7,'art','main',1)",
        )
        .await
        .expect("deep lineage is accepted, not capped");
        assert_eq!(
            scalar_i64(&conn, "SELECT depth FROM workflow_admissions").await,
            4096
        );
        conn.execute_batch(
            "INSERT INTO workflow_admissions \
             VALUES ('w2','w0',NULL,NULL,1,'not-json','h',7,'art','main',1)",
        )
        .await
        .expect_err("malformed ancestry rejected at the storage layer");
    }
}
