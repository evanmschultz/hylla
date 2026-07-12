//! Versioned schema migrations driven by SQLite `PRAGMA user_version`.
//!
//! A fresh file opens at `user_version = 0`; [`migrate`] applies every step
//! from the current version up to [`SCHEMA_VERSION`] and stamps the new
//! version. Re-opening an already-current file is a no-op. A file whose
//! version is *newer* than this build fails loudly
//! ([`SettingsError::UnsupportedSchemaVersion`]) rather than being read
//! through stale column assumptions.
//!
//! There is exactly one version today (v1). Future changes add a `migrate_v1_to_v2`
//! step + bump [`SCHEMA_VERSION`]; the v1 DDL below is FROZEN once shipped.

use libsql::Connection;

use crate::SettingsError;

/// The schema version this build produces. Bumped once per shipped migration.
pub const SCHEMA_VERSION: i64 = 1;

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
    match current {
        0 => {
            conn.execute_batch(DDL_V1).await?;
            // `PRAGMA user_version = ?` does not accept a bound parameter;
            // the value is a trusted in-crate constant, never user input.
            conn.execute_batch(&format!("PRAGMA user_version = {SCHEMA_VERSION}"))
                .await?;
            Ok(())
        }
        v if v == SCHEMA_VERSION => Ok(()),
        v if v > SCHEMA_VERSION => Err(SettingsError::UnsupportedSchemaVersion {
            found: v,
            supported: SCHEMA_VERSION,
        }),
        // 0 < v < SCHEMA_VERSION: an intermediate version — no such gap exists
        // while SCHEMA_VERSION == 1; future step-migrations fill this arm.
        v => Err(SettingsError::CorruptRow(format!(
            "no migration path from schema version {v}"
        ))),
    }
}
