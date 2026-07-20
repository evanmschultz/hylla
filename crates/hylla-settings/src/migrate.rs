//! Versioned schema migrations driven by SQLite `PRAGMA user_version`.
//!
//! A fresh file opens at `user_version = 0`; [`migrate`] applies every step
//! from the current version up to [`SCHEMA_VERSION`] and stamps the new
//! version. Re-opening an already-current file is a no-op. A file whose
//! version is *newer* than this build fails loudly
//! ([`SettingsError::UnsupportedSchemaVersion`]) rather than being read
//! through stale column assumptions.
//!
//! Four versions today (v1 base tables, v2 `trusted_paths`, v3
//! `workflow_events`, v4 `lsp_servers`). Each future change appends a
//! `DDL_V{n}` step keyed on the pre-step version in [`migrate`] and bumps
//! [`SCHEMA_VERSION`]; every shipped `DDL_V*` block is FROZEN once released —
//! later reshapes are new steps, never edits to an old block.

use libsql::Connection;

use crate::SettingsError;

/// The schema version this build produces. Bumped once per shipped migration.
pub const SCHEMA_VERSION: i64 = 4;

/// The v1 DDL: the four table definitions, applied by [`migrate`] as one
/// `execute_batch`. The `user_version` stamp is a SEPARATE `execute_batch`
/// issued after the DDL — the two are NOT one atomic unit (each statement
/// autocommits). Crash-recovery instead rests on every `CREATE` being
/// `IF NOT EXISTS` and the stamp landing only after the DDL: a fresh open
/// re-runs the idempotent DDL and re-stamps, never reading half-built schema.
///
/// Column contract (SPEC §14.1 / §14.3, plan DDL v1 — FROZEN):
/// - `settings`: KV, `value` is arbitrary JSON gated by `CHECK(json_valid)`.
/// - `harness_profiles`: the 10-field harness tuple; `cwd` NULL = per-run tmp
///   dir; `api_key_env_var` holds a variable *NAME* only — a secret VALUE is
///   never stored (values stay in env/keychain, HYLLA.md §12); `timeout_ms`
///   `CHECK(> 0)`.
/// - `prompt_templates`: per node-TYPE × ACTION template, composite PK, NO
///   generic-fallback row (missing key = fail-loud in the repo).
/// - `workflow_defs`: declarative DAG envelope; `definition` JSON gated by
///   `CHECK(json_valid)` — invalid JSON is rejected at the storage boundary.
const DDL_V1: &str = r#"
CREATE TABLE IF NOT EXISTS settings (
    key        TEXT PRIMARY KEY NOT NULL,
    value      TEXT NOT NULL CHECK (json_valid(value)),
    updated_at TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS harness_profiles (
    prefix          TEXT PRIMARY KEY NOT NULL,
    cmd             TEXT NOT NULL,
    headless_cmd    TEXT NOT NULL,
    args            TEXT NOT NULL CHECK (json_valid(args)),
    env             TEXT NOT NULL CHECK (json_valid(env)),
    cwd             TEXT,
    config_dir      TEXT NOT NULL,
    mcp_seed        TEXT CHECK (mcp_seed IS NULL OR json_valid(mcp_seed)),
    output_mode     TEXT NOT NULL,
    timeout_ms      INTEGER NOT NULL CHECK (timeout_ms > 0),
    api_auth_mode   TEXT NOT NULL,
    api_key_env_var TEXT,
    api_base_url    TEXT,
    updated_at      TEXT NOT NULL
);

CREATE TABLE IF NOT EXISTS prompt_templates (
    node_type  TEXT NOT NULL,
    action     TEXT NOT NULL,
    template   TEXT NOT NULL,
    updated_at TEXT NOT NULL,
    PRIMARY KEY (node_type, action)
);

CREATE TABLE IF NOT EXISTS workflow_defs (
    id             TEXT PRIMARY KEY NOT NULL,
    name           TEXT NOT NULL,
    schema_version INTEGER NOT NULL,
    definition     TEXT NOT NULL CHECK (json_valid(definition)),
    created_at     TEXT NOT NULL,
    updated_at     TEXT NOT NULL
);
"#;

/// The v2 DDL: the `trusted_paths` table backing the GDD/edit trust gate
/// (WAVE2 T1). Rows are canonical-absolute paths (see [`crate::trust`]) with a
/// coarse `kind` (a `repo` covers its subtree exactly like a `dir`; the label
/// is UX metadata) and an explicit `trusted`/`denied` `decision`. The domain
/// `CHECK`s mirror the typed enums as defense-in-depth: a raw insert that
/// bypasses the typed repo still cannot store an out-of-domain `kind`/`decision`.
/// FROZEN once shipped.
const DDL_V2: &str = r#"
CREATE TABLE IF NOT EXISTS trusted_paths (
    path       TEXT PRIMARY KEY NOT NULL,
    kind       TEXT NOT NULL CHECK (kind IN ('dir','repo')),
    decision   TEXT NOT NULL CHECK (decision IN ('trusted','denied')),
    decided_at TEXT NOT NULL
);
"#;

/// The v3 DDL: the append-only `workflow_events` log backing the workflow
/// engine's event taxonomy + kanban fold (WAVE2 W4, DL-10 #4 — workflow event
/// metadata lives in settings.db; audit.db stays tool-call ground-truth only).
///
/// Append-only by contract: the typed repo issues INSERT exclusively (no
/// UPDATE/DELETE), so `id` (a monotonic UUIDv7 string minted per emitter) is a
/// stable subscription CURSOR — `events_after(id)` streams strictly-later rows
/// and replaying from `"0"` reproduces any pure-fold projection (the kanban
/// board) byte-for-byte. `payload` is JSON gated by `CHECK(json_valid)`: a raw
/// malformed insert is rejected at the storage boundary. The
/// `(run_id, id)` index serves per-run cursored subscription without a full
/// scan. FROZEN once shipped.
const DDL_V3: &str = r#"
CREATE TABLE IF NOT EXISTS workflow_events (
    id        TEXT PRIMARY KEY NOT NULL,
    ts_ms     INTEGER NOT NULL,
    scope     TEXT NOT NULL,
    run_id    TEXT,
    workflow  TEXT,
    step_key  TEXT,
    name      TEXT NOT NULL,
    payload   TEXT NOT NULL CHECK (json_valid(payload))
);
CREATE INDEX IF NOT EXISTS idx_workflow_events_run ON workflow_events (run_id, id);
"#;

/// The v4 DDL: the `lsp_servers` table backing the BYO LSP registry (UNIT L1,
/// DL-60 fork 7 — settings.db is the ratified home). One row per `language`
/// (PK), holding the launch `command`, its `args` (a JSON array), and optional
/// `root_markers` (a JSON array of workspace-root sentinel filenames, e.g.
/// `Cargo.toml`; NULL = the L2 gate falls back to its own default anchor).
///
/// BYO-ONLY by contract: ZERO rows ship pre-seeded — an absent language is a
/// typed [`crate::SettingsError::LspNotRegistered`] miss the L2 gate branches
/// on, NEVER a silent built-in fallback.
///
/// COLUMN-SHAPE LAYERING (two guards, distinct strength — NOT one):
///   1. The DB `CHECK(json_valid)` is a JSON-VALIDITY FLOOR only: it rejects a
///      raw insert of non-JSON bytes (`'not-json'`) but ADMITS any valid JSON
///      of the WRONG shape — `json_valid('5')` / `json_valid('{}')` are TRUE,
///      so a raw `args = '5'` insert bypassing [`crate::lsp`] IS storable. The
///      CHECK does not (and a `json_valid` CHECK cannot) enforce array-of-string
///      shape.
///   2. Array-of-string SHAPE is enforced by the TYPED Rust boundary, not the
///      CHECK: [`crate::lsp::SettingsDb::lsp_set`] takes `Vec<String>` and
///      serializes it, so the write path STRUCTURALLY cannot emit a non-array;
///      and the read path [`crate::lsp`]'s `row_to_lsp` reconstructs via
///      `Vec<String>`, so a raw-inserted valid-but-non-array blob surfaces as a
///      typed [`crate::SettingsError::Json`] at read — never a silent bad value.
///
/// FROZEN once shipped.
const DDL_V4: &str = r#"
CREATE TABLE IF NOT EXISTS lsp_servers (
    language     TEXT PRIMARY KEY NOT NULL,
    command      TEXT NOT NULL,
    args         TEXT NOT NULL CHECK (json_valid(args)),
    root_markers TEXT CHECK (root_markers IS NULL OR json_valid(root_markers)),
    updated_at   TEXT NOT NULL
);
"#;

/// Reads the current `PRAGMA user_version` (0 on a fresh file).
async fn user_version(conn: &Connection) -> Result<i64, SettingsError> {
    let mut rows = conn.query("PRAGMA user_version", ()).await?;
    let row = rows
        .next()
        .await?
        .ok_or_else(|| SettingsError::CorruptRow("PRAGMA user_version returned no row".into()))?;
    Ok(row.get::<i64>(0)?)
}

/// Migrates the connection's database up to [`SCHEMA_VERSION`].
///
/// Idempotent: a file already at the target version returns `Ok` untouched.
/// A file at a version this build does not know is refused with
/// [`SettingsError::UnsupportedSchemaVersion`].
///
/// # Errors
/// Driver failures, or a `user_version` above [`SCHEMA_VERSION`].
pub(crate) async fn migrate(conn: &Connection) -> Result<(), SettingsError> {
    let current = user_version(conn).await?;
    if current > SCHEMA_VERSION {
        return Err(SettingsError::UnsupportedSchemaVersion {
            found: current,
            supported: SCHEMA_VERSION,
        });
    }
    // Step-wise from the on-disk version to SCHEMA_VERSION. Each step's DDL is
    // idempotent (`IF NOT EXISTS`), and the `user_version` stamp lands only
    // after its DDL — so a crash mid-migration re-runs the same step cleanly on
    // the next open, never reading half-built schema (a v0 file replays all
    // steps; a v2 file replays only DDL_V3).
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
                conn.execute_batch(DDL_V3).await?;
            }
            3 => {
                conn.execute_batch(DDL_V4).await?;
            }
            // Unreachable while SCHEMA_VERSION == 4: every gap has a step above.
            other => {
                return Err(SettingsError::CorruptRow(format!(
                    "no migration step from schema version {other}"
                )));
            }
        }
        v += 1;
        // `PRAGMA user_version = ?` does not accept a bound parameter; `v` is a
        // trusted in-crate step counter, never user input.
        conn.execute_batch(&format!("PRAGMA user_version = {v}"))
            .await?;
    }
    Ok(())
}
