//! Versioned schema migrations driven by SQLite `PRAGMA user_version`.
//!
//! A fresh file opens at `user_version = 0`; [`migrate`] applies every step
//! from the current version up to [`SCHEMA_VERSION`] and stamps the new
//! version. Re-opening an already-current file is a no-op. A file whose
//! version is *newer* than this build fails loudly
//! ([`SettingsError::UnsupportedSchemaVersion`]) rather than being read
//! through stale column assumptions.
//!
//! Ten versions today (v1 base tables, v2 `trusted_paths`, v3
//! `workflow_events`, v4 `lsp_servers`, v5 `trusted_paths.artifact_id`
//! target-binding, v6 `trusted_paths.reserve_refs` + `.bound_durable`
//! refcounted first-write reserves, v7 `gdd_sessions` identity registry, v8
//! `gdd_sessions.generation` owner token, v9 `usage_skills` harness usage-skill
//! store — DL-88, v10 drops the plaintext `harness_profiles.env` column after
//! harvesting its variable NAMES to the durable `migration.v10.env_dropped`
//! marker, under `secure_delete` + a truncating checkpoint so freed pages
//! cannot retain secret VALUES — DL-168, v11 rebuilds `harness_profiles` as
//! `name` PK + ONE `argv` array, collapsing `prefix|cmd|headless_cmd|args` —
//! DL-178). Each future change appends a `DDL_V{n}`
//! step keyed on the pre-step version in [`migrate`] and bumps
//! [`SCHEMA_VERSION`]; every shipped `DDL_V*` block is FROZEN once released —
//! later reshapes are new steps, never edits to an old block.

use std::collections::BTreeSet;

use hylla_config::EnvVarName;
use libsql::{Connection, TransactionBehavior, Value};
use serde_json::Value as JsonValue;

use crate::{SettingsError, util};

/// The schema version this build produces. Bumped once per shipped migration.
pub const SCHEMA_VERSION: i64 = 11;

/// The v1 DDL: the four table definitions, applied by [`migrate`] as one
/// `execute_batch`. The `user_version` stamp is a SEPARATE `execute_batch`
/// issued after the DDL — the two are NOT one atomic unit (each statement
/// autocommits). Crash-recovery instead rests on every `CREATE` being
/// `IF NOT EXISTS` and the stamp landing only after the DDL: a fresh open
/// re-runs the idempotent DDL and re-stamps, never reading half-built schema.
///
/// Column contract (SPEC §14.1 / §14.3, plan DDL v1 — FROZEN):
/// - `settings`: KV, `value` is arbitrary JSON gated by `CHECK(json_valid)`.
/// - `harness_profiles`: the harness tuple; `cwd` NULL = per-run tmp dir;
///   `api_key_env_var` holds a variable *NAME*, its value read from the
///   environment at spawn time. The `env` column here is the plaintext one v10
///   drops; the write path refuses the env MAP by NAME before serialization.
///   That refusal is the env map ONLY — every other column, `args` here and
///   `argv` from v11, is stored as declared and never content-screened
///   (HYLLA.md §12). `timeout_ms` `CHECK(> 0)`.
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

/// The v5 DDL: adds the nullable `artifact_id` binding column to
/// `trusted_paths` (D4c target-binding, AF22/MAJOR-3 fix). A trusted ROOT binds
/// (TOFU on first GDD write, or explicit `trust_bind`) to the `artifact_id` a
/// leg writes; a later write claiming a DIFFERENT artifact under that root is
/// refused (the [`crate::trust`] gate). NULL = unbound (every pre-v5 row, and
/// every `denied` row). Branch is deliberately NOT part of the key (DL-82).
///
/// UNLIKE the CREATE-IF-NOT-EXISTS steps, `ALTER TABLE ADD COLUMN` is NOT
/// self-idempotent (a re-run raises "duplicate column"), so [`migrate`] guards
/// it with a `PRAGMA table_info` presence check ([`column_exists`]) — a crash
/// between this ALTER and its `user_version` stamp re-runs the step cleanly,
/// preserving the module's crash-recovery contract without string-matching the
/// duplicate-column driver error. FROZEN once shipped.
const DDL_V5: &str = r#"
ALTER TABLE trusted_paths ADD COLUMN artifact_id TEXT;
"#;

/// The v6 DDL: adds the two REFCOUNTED first-write-reserve columns to
/// `trusted_paths` (F2, sol r2 finding-2 — the DB-backed reservation fix). The
/// v5 model bound/unbound the whole `artifact_id` with a single CAS, so a
/// concurrent SAME-artifact leg that lost the bind CAS proceeded PIN-LESS while
/// a releasing winner nulled the binding out from under it (sol's
/// counterexample: the write landed on a now-unbound root). Two columns split
/// the two concepts the single CAS conflated:
/// - `reserve_refs` = count of IN-FLIGHT first-write reservations pinning the
///   root. A pre-durable-write FAILURE decrements; the binding is nulled ONLY
///   when it hits 0 (no holder left), so a co-holder's release can never strand
///   another in-flight leg. Normally returns to 0 once a leg settles — a `> 0`
///   row seen after a crash is a STALE in-flight reserve. It is NOT auto-cleared
///   at open (that would clobber a LIVE cross-process holder's ref, sol r3
///   finding 1); it is left conservative-safe (`> 0` blocks the unbind guard, so
///   the binding is retained) and DIAGNOSABLE via [`SettingsDb::trust_list`],
///   cleared only by the EXPLICIT [`SettingsDb::trust_repair_stale_reserves`]
///   operator repair.
/// - `bound_durable` = 1 once ANY leg DURABLY mutated under the root (the
///   permanent TOFU pin). Once set, a later leg's `reserve_refs`-hits-0 release
///   NEVER unbinds — a failed subsequent edit cannot un-TOFU a root an artifact
///   already wrote to.
///
/// Both carry domain `CHECK`s (`reserve_refs >= 0`, `bound_durable IN (0,1)`)
/// as defense-in-depth. Like the v5 step, each `ALTER ADD COLUMN` is NOT
/// self-idempotent, so [`migrate`] guards EACH with its own `column_exists`
/// probe (a crash between the two ALTERs re-runs only the missing one). FROZEN
/// once shipped.
const DDL_V6_REFS: &str = r#"
ALTER TABLE trusted_paths ADD COLUMN reserve_refs INTEGER NOT NULL DEFAULT 0
    CHECK (reserve_refs >= 0);
"#;

/// The second half of the v6 step (see [`DDL_V6_REFS`]): the durable-pin flag.
/// Guarded independently so a crash between the two ADD COLUMNs recovers.
///
/// Existing BOUND rows (`artifact_id IS NOT NULL`) migrate as `bound_durable = 1`,
/// NOT the column's `0` default (sol r3 finding 5): a v5 binding came
/// predominantly from an explicit `trust_bind` or a landed first-write — real,
/// already-written claims — and defaulting a historical pin to nondurable lets the
/// next acquire-then-pre-mutation-failure cycle unbind it (the `reserve_refs=0 AND
/// bound_durable=0` unbind guard fires) and hand the root to a rival. New/unbound
/// rows keep the `0` default.
///
/// NOT literally "durable by construction" (sol r3 re-QA finding 8): v5 CAS-bound
/// at ACQUIRE time, so a v5 crash-orphan (acquire-bound, crashed BEFORE the write)
/// — and a denied row that PRESERVED a prior `artifact_id` — also carry a non-null
/// `artifact_id` and thus migrate to `bound_durable = 1`, becoming a false-pin for
/// a root never written under. This is the CONSERVATIVE-SAFE direction (a false
/// pin locks rivals out — no authority hole; the opposite default would OPEN one),
/// reconcilable only by a manual `trust_bind` re-run — `hylla trust repair` never
/// clears a `bound_durable = 1` row. Accepted operator-surprise, not a correctness
/// hole.
///
/// The `ALTER` + backfill `UPDATE` run in ONE transaction so a crash between them
/// cannot leave the column added but the backfill unapplied (which the
/// `column_exists` guard would then skip forever).
const DDL_V6_DURABLE: &str = r#"
BEGIN;
ALTER TABLE trusted_paths ADD COLUMN bound_durable INTEGER NOT NULL DEFAULT 0
    CHECK (bound_durable IN (0,1));
UPDATE trusted_paths SET bound_durable = 1 WHERE artifact_id IS NOT NULL;
COMMIT;
"#;

/// The v7 DDL: the `gdd_sessions` table backing the GDD edit-session identity
/// registry (D7/D8, DL-82(5) — closes the DL-84 S2 cross-shadow-session clobber).
/// One row per WORKING BAND (`(artifact_id, branch, band)` composite PK), pinning
/// the FIRST identity (`session_id` / `shadow_id`, either nullable) that writes
/// it; a later write by a DIFFERENT identity is a fail-loud conflict in
/// [`crate::session`]. Band-keyed (not identity-keyed) is load-bearing: S2 is the
/// band→identity direction. FROZEN once shipped.
const DDL_V7: &str = r#"
CREATE TABLE IF NOT EXISTS gdd_sessions (
    artifact_id TEXT NOT NULL,
    branch      TEXT NOT NULL,
    band        INTEGER NOT NULL,
    session_id  TEXT,
    shadow_id   TEXT,
    bound_at    TEXT NOT NULL,
    PRIMARY KEY (artifact_id, branch, band)
);
"#;

/// The v8 DDL: adds `gdd_sessions.generation` — the OWNER TOKEN that makes the
/// session-pin release a GENERATION-CONDITIONED delete (finding 3 ABA close).
/// A key-only clear could delete a LIVE successor's pin: request A binds a band,
/// fails early, and queues an ASYNC drop-clear; a same-identity request B then
/// re-binds/continues the band and lands rows; A's delayed key-only clear would
/// then erase B's live pin, handing the band to a rival. `bind_or_check` claims a
/// FRESH generation ATOMICALLY on every bind AND every same-identity continuation
/// (so B's claim invalidates A's captured generation), and the release clears
/// ONLY `WHERE generation = <captured>` — A's stale clear no-ops. `DEFAULT 0` back-
/// fills any v7 row (a pre-upgrade pin the next bind re-stamps). Guarded ADD COLUMN
/// (crash-replay idempotent). FROZEN once shipped.
const DDL_V8: &str = r#"
ALTER TABLE gdd_sessions ADD COLUMN generation INTEGER NOT NULL DEFAULT 0;
"#;

/// The v9 DDL: the `usage_skills` table backing Hylla's harness usage-skill store (DL-88,
/// SPEC §6.14 — "Hylla ships harness usage skills"). One row per skill `name` (PK), holding the
/// rendered skill `content` (markdown, opaque to this crate) + `updated_at`. Purely ADDITIVE
/// (`CREATE TABLE IF NOT EXISTS`, self-idempotent — no guarded ALTER), so a crash between the
/// DDL and its `user_version` stamp re-runs cleanly. `hylla skill install` upserts the rendered
/// onboarding skill here (the canonical editable copy) and also writes it to an explicit
/// `--dest`. FROZEN once shipped.
const DDL_V9: &str = r#"
CREATE TABLE IF NOT EXISTS usage_skills (
    name       TEXT PRIMARY KEY NOT NULL,
    content    TEXT NOT NULL,
    updated_at TEXT NOT NULL
);
"#;

/// The v10 DDL: DROPS the plaintext `harness_profiles.env` column (HYLLA.md §12
/// — env NAMES persist, VALUES stay in env/keychain and never land on disk).
/// Runs only AFTER [`record_dropped_env_names`] has harvested the names.
///
/// Shape after the drop: 14 -> 13 columns; PK `prefix` SURVIVES, the
/// `timeout_ms > 0` CHECK SURVIVES, `mcp_seed` stays NULLABLE (DL-164 FORK-2).
/// SQLite's `DROP COLUMN` rewrites the table, so those survivals are asserted,
/// not assumed. The column-level `CHECK (json_valid(env))` does NOT block the
/// drop on this libsql (measured: d3.7's `dropped_env_column_replays_as_noop`
/// executes this exact ALTER) — no manual table rebuild needed.
///
/// THE DROP DOES NOT ERASE. `docs/evidence/D2A_V10_DELETE_MODE.txt` M4: with
/// `secure_delete=OFF` the sentinel value stayed readable at `offset=130091` at
/// all four measurement points AFTER the drop. Byte erasure comes from
/// [`enable_secure_delete`], never from this ALTER.
///
/// NOT self-idempotent — M5 measured the bare replay as
/// `no such column: "env"`, so a crash between this DDL and its `user_version`
/// stamp would hard-fail the db FOREVER. [`migrate`] therefore guards it with
/// the same [`column_exists`] probe as v5/v6/v8. FROZEN once shipped.
const DDL_V10_DROP_ENV: &str = r#"
ALTER TABLE harness_profiles DROP COLUMN env;
"#;

/// The v11 DDL: the REBUILT `harness_profiles` under its staging name, plus the
/// column copy. Collapses `prefix|cmd|headless_cmd|args` into `name` (PK) +
/// ONE `argv` JSON array (HYLLA.md §1 — *calling an agent is JUST running a CLI
/// command*: the split shape is structurally disjoint from
/// `hylla-harness/src/profile.rs`'s `Vec<String>` argv, and that crate's
/// `deny_unknown_fields` boundary makes every shipped row un-spawnable).
///
/// `argv` here is only the PLACEHOLDER `json_array(cmd)`; the real
/// `[cmd] ++ args` value is bound per row by [`collapse_profiles_to_argv`].
/// WHY not in SQL: argv ORDER is the entire semantic, and the only pure-SQL
/// prepend (`json_group_array` over a `UNION ALL` with an ordering column)
/// rests on aggregate input order, which SQLite does not guarantee. The whole
/// rebuild runs in ONE transaction, so the placeholder never ships.
///
/// `DROP TABLE IF EXISTS` first: reached only while the ORIGINAL table is still
/// intact (the `prefix` probe in [`collapse_profiles_to_argv`]), so any staging
/// residue is garbage, never data. `mcp_seed` NULLability and the
/// `timeout_ms > 0` CHECK are carried across deliberately — a rebuild silently
/// dropping a CHECK is invisible to a column count. FROZEN once shipped.
const DDL_V11: &str = r#"
DROP TABLE IF EXISTS harness_profiles_v11;

CREATE TABLE harness_profiles_v11 (
    name            TEXT PRIMARY KEY NOT NULL,
    argv            TEXT NOT NULL CHECK (json_valid(argv)),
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

INSERT INTO harness_profiles_v11 (name, argv, cwd, config_dir, mcp_seed, output_mode,
    timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at)
SELECT prefix, json_array(cmd), cwd, config_dir, mcp_seed, output_mode,
    timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at
FROM harness_profiles;
"#;

/// True iff `table` already has a column named `column`, via `PRAGMA
/// table_info`. Backs the idempotent guard for the non-idempotent v5 `ALTER
/// TABLE ADD COLUMN` step. `table`/`column` are in-crate constants (never user
/// input), so the interpolated PRAGMA is injection-free.
async fn column_exists(
    conn: &Connection,
    table: &str,
    column: &str,
) -> Result<bool, SettingsError> {
    let mut rows = conn
        .query(&format!("PRAGMA table_info({table})"), ())
        .await?;
    while let Some(row) = rows.next().await? {
        // table_info columns: (cid, name, type, notnull, dflt_value, pk).
        let name: String = row.get(1)?;
        if name == column {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Turns ON `PRAGMA secure_delete` for THIS connection and PROVES it took.
///
/// The pragma is per-connection and OFF by default (probed:
/// `docs/evidence/D2A_V10_MECHANISM.txt` — `secure_delete_default=0`, and
/// `secure_delete=1` once set), so nothing inherits it from the file and the
/// migration connection must set it ITSELF. The READ-BACK is the load-bearing
/// half: with the pragma off, that same probe found a dropped 100 KB secret
/// still readable at byte 130059 of the live `.db` at EVERY scan point,
/// including after close. A future libsql that silently ignored the pragma
/// would make every downstream byte-erasure claim vacuous — asserting the
/// read-back turns that into a typed, detectable failure instead.
///
/// # Errors
/// Driver failures, a missing pragma row, or a read-back other than `1`
/// ([`SettingsError::SecureDeleteUnavailable`]).
async fn enable_secure_delete(conn: &Connection) -> Result<(), SettingsError> {
    conn.execute_batch("PRAGMA secure_delete=ON").await?;
    let mut rows = conn.query("PRAGMA secure_delete", ()).await?;
    let row = rows
        .next()
        .await?
        .ok_or_else(|| SettingsError::CorruptRow("PRAGMA secure_delete returned no row".into()))?;
    let observed: i64 = row.get(0)?;
    if observed != 1 {
        return Err(SettingsError::SecureDeleteUnavailable { observed });
    }
    Ok(())
}

/// Harvests env-var NAMES out of the legacy `harness_profiles.env` blobs into
/// the durable `migration.v10.env_dropped` marker, ahead of the v10 column
/// DROP that destroys them.
///
/// NAMES ONLY, and that is the whole point: the dropped column held plaintext
/// VALUES (HYLLA.md §12 — names persist, values stay in env). A value is never
/// bound, formatted, logged, or embedded in an error here — hence the
/// `JsonValue::Object` walk instead of a `BTreeMap<String, String>` decode,
/// whose serde type-mismatch message would quote the offending VALUE verbatim.
///
/// The missing-column branch is REPLAY tolerance: v10's DDL and its
/// `user_version` stamp are separate autocommits, so a crash between them
/// re-enters this step with `env` already gone; recording is then already done
/// and the marker must be left as-is.
///
/// Merge, never overwrite — an earlier partial run's names would otherwise be
/// lost. Empty harvest writes nothing (no vacuous marker on an env-less db).
///
/// PRIOR MARKER = UNTRUSTED, AND ITS DECODE MUST NEVER ABORT. `setting_set`
/// admits any key/value, so `migration.v10.env_dropped` can pre-exist with
/// arbitrary user-authored JSON. Two rules, both deliberate, DO NOT "fix" them
/// back into a hard failure:
/// 1. non-string array entries are DROPPED SILENTLY — a non-string is not a
///    variable name, so nothing of value is lost, whereas a serde type-mismatch
///    error would quote the offending element VERBATIM (same leak class as the
///    `env` walk above);
/// 2. an unparseable marker, or one that is not a JSON array, is treated as
///    EMPTY and the harvest + DROP proceed. TRADEOFF, stated explicitly:
///    aborting here leaves the plaintext-value `env` column ON DISK — a
///    denial-of-migration that is strictly worse than an imperfect names list.
///    Erasing the secret outranks completeness of the marker.
///
/// # Errors
/// Driver failures, a non-object/invalid-JSON `env` blob, or timestamp
/// formatting. A malformed prior marker is NOT an error (above).
async fn record_dropped_env_names(conn: &Connection) -> Result<(), SettingsError> {
    if !column_exists(conn, "harness_profiles", "env").await? {
        return Ok(());
    }
    let mut names: BTreeSet<String> = BTreeSet::new();
    let mut rows = conn.query("SELECT env FROM harness_profiles", ()).await?;
    while let Some(row) = rows.next().await? {
        let raw: String = row.get(0)?;
        let parsed: JsonValue = serde_json::from_str(&raw).map_err(|_| {
            SettingsError::CorruptRow("harness_profiles.env is not valid JSON".into())
        })?;
        let JsonValue::Object(map) = parsed else {
            return Err(SettingsError::CorruptRow(
                "harness_profiles.env is not a JSON object".into(),
            ));
        };
        names.extend(map.into_iter().map(|(name, _value)| name));
    }
    if names.is_empty() {
        return Ok(());
    }
    let key = Value::Text("migration.v10.env_dropped".to_string());
    let mut prior = conn
        .query("SELECT value FROM settings WHERE key = ?1", [key.clone()])
        .await?;
    if let Some(row) = prior.next().await? {
        let raw: String = row.get(0)?;
        // Serde error DISCARDED, never wrapped: its `Display` quotes the
        // offending element and `SettingsError`'s source rendering would carry
        // it out to any caller that logs. Non-array => empty, never abort.
        let prior_items = match serde_json::from_str::<JsonValue>(&raw) {
            Ok(JsonValue::Array(items)) => items,
            Ok(_) | Err(_) => Vec::new(),
        };
        names.extend(prior_items.into_iter().filter_map(|item| match item {
            JsonValue::String(name) => Some(name),
            _ => None,
        }));
    }
    // `settings.value` is CHECK(json_valid) — the marker is a JSON array, never
    // a bare string. Raw upsert: `migrate` holds only a `Connection`, so
    // `SettingsDb::setting_set` is out of reach here.
    conn.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
        [
            key,
            Value::Text(serde_json::to_string(&names)?),
            Value::Text(util::now_rfc3339()?),
        ],
    )
    .await?;
    Ok(())
}

/// `PRAGMA wal_checkpoint(TRUNCATE)`, hard-failing a BUSY return.
///
/// [`migrate`]'s v10 arm calls this UNCONDITIONALLY, OUTSIDE the
/// [`column_exists`] DROP guard, for FORWARD-SAFETY ONLY — **not** to close a
/// crash window. The shipped mode is `journal_mode=delete` (measured M1;
/// nothing in this crate issues `PRAGMA journal_mode`), where the pragma is a
/// safe no-op: one row, `busy=0 log=-1 checkpointed=-1`, no error (M2) — hence
/// no mode branch to rot. On that path the dropped secret is ALREADY gone
/// BEFORE the checkpoint (M3: `point=2 found=false`); `secure_delete=ON` is the
/// load-bearing element, this call is not. It becomes load-bearing only if a
/// future build enables WAL, where the WAL probe measured the secret still
/// readable pre-checkpoint. Evidence:
/// `docs/evidence/D2A_V10_DELETE_MODE.txt` M1/M2/M3.
///
/// # Errors
/// Driver failures, a missing pragma row, or `busy != 0`
/// ([`SettingsError::CorruptRow`]) — BUSY means frames were left unretired, so
/// it is surfaced, never logged-and-continued.
async fn checkpoint_truncate(conn: &Connection) -> Result<(), SettingsError> {
    // RETURNS A ROW (busy, log, checkpointed) — `execute` would discard it, and
    // the BUSY signal with it.
    let mut rows = conn.query("PRAGMA wal_checkpoint(TRUNCATE)", ()).await?;
    let row = rows.next().await?.ok_or_else(|| {
        SettingsError::CorruptRow("PRAGMA wal_checkpoint(TRUNCATE) returned no row".into())
    })?;
    let busy: i64 = row.get(0)?;
    if busy != 0 {
        // Typed fail-loud. `CorruptRow` rather than a dedicated variant because
        // `error.rs` is outside this change's scope; it is the same treatment
        // the other pragma anomalies in this module already get.
        return Err(SettingsError::CorruptRow(format!(
            "PRAGMA wal_checkpoint(TRUNCATE) returned busy={busy}; WAL frames not retired"
        )));
    }
    Ok(())
}

/// Refuses the v11 rebuild when a stored `api_key_env_var` is not a canonical
/// variable NAME, through the SAME [`EnvVarName::parse`] the write doors and the
/// config cascade use — one definition, so a row that could not be WRITTEN today
/// cannot be MIGRATED forward either.
///
/// Runs BEFORE any DDL: the transaction never opens, so the file stays on v10
/// with no staging residue and the operator can correct the row and re-run.
/// Repairing the column here — dropping, blanking, quarantining — would silence
/// exactly the credential leak this refusal exists to surface.
///
/// The row's `prefix` reaches both the validator's declaration-site label and
/// the refusal, and a v10 row could be written with the same paste in the PK and
/// the key column alike — so it is minted once through
/// [`SettingsError::api_key_refusal_label`] and that one value feeds both.
///
/// # Errors
/// Driver failures, or [`SettingsError::StoredApiKeyEnvVarInvalid`] naming the
/// first offending row. The stored string is never read into the error: it may
/// BE the secret.
async fn reject_stored_key_var_names(conn: &Connection) -> Result<(), SettingsError> {
    let mut rows = conn
        .query(
            "SELECT prefix, api_key_env_var FROM harness_profiles \
             WHERE api_key_env_var IS NOT NULL ORDER BY prefix",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        let (prefix, declared): (String, String) = (row.get(0)?, row.get(1)?);
        let label = SettingsError::api_key_refusal_label(&prefix, &declared);
        if let Err(source) = EnvVarName::parse(&label, declared) {
            return Err(SettingsError::StoredApiKeyEnvVarInvalid {
                name: label,
                source: Box::new(source),
            });
        }
    }
    Ok(())
}

/// Rebuilds `harness_profiles` into the v11 shape: `name` PK + ONE `argv`
/// (`[cmd] ++ args`, DL-178 — never a whitespace split of `headless_cmd`, the
/// shell-splitting `hylla-harness/src/profile.rs` forbids).
///
/// DIVERGENT `headless_cmd != cmd` = LOUD REFUSAL naming the ROWS, issued
/// BEFORE any DDL: two commands cannot collapse into one argv, and guessing
/// which survives would be silent data loss. Lossless for all three shipped
/// defaults (each has `headless_cmd == cmd`); only user-edited rows block.
///
/// CRASH MODEL — two guards, both load-bearing (DL-179 F3/F5):
/// 1. the rebuild is ONE `BEGIN IMMEDIATE` transaction, so `execute_batch`'s
///    per-statement autocommit can never expose a dropped-but-unrenamed state;
/// 2. the replay probe tests the SURVIVING artifact, not the vanished one. The
///    v10-style `column_exists` guard is correct for a single `DROP COLUMN`
///    (column gone ⇒ done) and WRONG here: probed on `prefix` alone, a replay
///    over a dropped-but-unrenamed db reports "already v11" and loses
///    `harness_profiles` FOREVER while `user_version` is still 10 (measured,
///    `docs/evidence/D2B_V11_PROBE.txt` LEG E). So an absent `prefix` plus a
///    present `harness_profiles_v11` RESUMES the rename.
///
/// BUSY POSTURE = FAIL LOUD, no retry (DECIDED, not defaulted). `settings.db`
/// is multi-process, and LEG D reproduced `database is locked` at `CREATE
/// TABLE` with ZERO mutation whenever another connection held an UNDRAINED
/// cursor. A schema rebuild is not the DL-118 create-only-INSERT case: a rival
/// connection that survives the swap holds a STALE schema (LEG D measured `no
/// such column: name` on it), so the operator must quiesce, not have Hylla
/// spin. A lock NEVER becomes overwrite authority.
///
/// # Errors
/// Driver failures (incl. BUSY), a divergent `headless_cmd`, a non-array
/// `args`, or an argv update that fails to touch exactly its row — all
/// [`SettingsError::CorruptRow`] (`error.rs` is outside this change's scope,
/// matching [`checkpoint_truncate`]). Messages name ROWS and COLUMNS only; the
/// `args` decode is untyped (`JsonValue`) with the serde error DISCARDED, since
/// a type-mismatch `Display` quotes stored content verbatim (DL-169).
async fn collapse_profiles_to_argv(conn: &Connection) -> Result<(), SettingsError> {
    if !column_exists(conn, "harness_profiles", "prefix").await? {
        let mut rows = conn
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [Value::Text("harness_profiles_v11".to_string())],
            )
            .await?;
        let staged = rows.next().await?.is_some();
        drop(rows); // Undrained cursor => `database is locked` on the next DDL.
        if staged {
            conn.execute_batch("ALTER TABLE harness_profiles_v11 RENAME TO harness_profiles")
                .await?;
        }
        return Ok(());
    }
    reject_stored_key_var_names(conn).await?;
    let mut diverged: Vec<String> = Vec::new();
    let mut rows = conn
        .query(
            "SELECT prefix FROM harness_profiles WHERE headless_cmd <> cmd ORDER BY prefix",
            (),
        )
        .await?;
    while let Some(row) = rows.next().await? {
        diverged.push(row.get(0)?);
    }
    drop(rows);
    if !diverged.is_empty() {
        return Err(SettingsError::CorruptRow(format!(
            "v11 refused: headless_cmd differs from cmd in harness_profiles row(s): [{}] \
             — declare ONE argv for each before upgrading",
            diverged.join(", ")
        )));
    }
    let mut collapsed: Vec<(String, String)> = Vec::new();
    let mut rows = conn
        .query("SELECT prefix, cmd, args FROM harness_profiles", ())
        .await?;
    while let Some(row) = rows.next().await? {
        let (prefix, cmd, raw): (String, String, String) = (row.get(0)?, row.get(1)?, row.get(2)?);
        let Ok(JsonValue::Array(args)) = serde_json::from_str::<JsonValue>(&raw) else {
            return Err(SettingsError::CorruptRow(format!(
                "harness_profiles.args is not a JSON array in row {prefix}"
            )));
        };
        let argv: Vec<JsonValue> = std::iter::once(JsonValue::String(cmd))
            .chain(args)
            .collect();
        collapsed.push((prefix, serde_json::to_string(&argv)?));
    }
    drop(rows);
    let tx = conn
        .transaction_with_behavior(TransactionBehavior::Immediate)
        .await?;
    tx.execute_batch(DDL_V11).await?;
    for (name, argv) in collapsed {
        let touched = tx
            .execute(
                "UPDATE harness_profiles_v11 SET argv = ?2 WHERE name = ?1",
                [Value::Text(name.clone()), Value::Text(argv)],
            )
            .await?;
        if touched != 1 {
            // Fail loud: a miss would ship the `json_array(cmd)` placeholder,
            // silently discarding that row's declared args.
            return Err(SettingsError::CorruptRow(format!(
                "v11 argv update touched {touched} rows for profile {name}"
            )));
        }
    }
    tx.execute_batch(
        "DROP TABLE harness_profiles; \
         ALTER TABLE harness_profiles_v11 RENAME TO harness_profiles",
    )
    .await?;
    tx.commit().await?;
    Ok(())
}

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
/// Driver failures, a `user_version` above [`SCHEMA_VERSION`], an unavailable
/// `secure_delete` ([`SettingsError::SecureDeleteUnavailable`]), or a BUSY
/// checkpoint ([`checkpoint_truncate`]).
pub(crate) async fn migrate(conn: &Connection) -> Result<(), SettingsError> {
    // FIRST, ahead of the version read: `secure_delete` is per-connection, so
    // an ALREADY-CURRENT file (which skips every step below) needs it just as
    // much as an upgrading one, and it must be established before ANY page of
    // this connection's lifetime can be freed.
    enable_secure_delete(conn).await?;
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
            4 => {
                // Guarded: `ALTER ADD COLUMN` is not self-idempotent, so skip it
                // when a crash-replay already added the column (crash-recovery
                // contract). Fail-loud on any driver error, never a swallow.
                if !column_exists(conn, "trusted_paths", "artifact_id").await? {
                    conn.execute_batch(DDL_V5).await?;
                }
            }
            5 => {
                // Two guarded ADD COLUMNs (F2 refcount). Each probes its OWN
                // column so a crash between the two ALTERs re-runs only the
                // missing half — never a "duplicate column" on replay.
                if !column_exists(conn, "trusted_paths", "reserve_refs").await? {
                    conn.execute_batch(DDL_V6_REFS).await?;
                }
                if !column_exists(conn, "trusted_paths", "bound_durable").await? {
                    conn.execute_batch(DDL_V6_DURABLE).await?;
                }
            }
            6 => {
                conn.execute_batch(DDL_V7).await?;
            }
            7 => {
                // Guarded: `ALTER ADD COLUMN` is not self-idempotent, so skip it
                // when a crash-replay already added `generation` (crash-recovery
                // contract). Fail-loud on any driver error, never a swallow.
                if !column_exists(conn, "gdd_sessions", "generation").await? {
                    conn.execute_batch(DDL_V8).await?;
                }
            }
            8 => {
                // Additive CREATE-IF-NOT-EXISTS — self-idempotent, no guard needed.
                conn.execute_batch(DDL_V9).await?;
            }
            9 => {
                // Harvest env NAMES BEFORE the v10 DROP (d3.8) destroys the
                // column. LIVE since d3.10 bumped SCHEMA_VERSION to 10.
                record_dropped_env_names(conn).await?;
                // Guarded: `DROP COLUMN` is not self-idempotent (measured
                // replay = `no such column: "env"`), so a crash between this
                // DDL and its `user_version` stamp must re-enter cleanly.
                if column_exists(conn, "harness_profiles", "env").await? {
                    conn.execute_batch(DDL_V10_DROP_ENV).await?;
                }
                // OUTSIDE the guard, unconditional: a no-op in the shipped
                // delete mode (M2), forward-safety if a future build enables
                // WAL. See `checkpoint_truncate` — NOT a crash-window fix.
                checkpoint_truncate(conn).await?;
            }
            10 => {
                // NOT a `column_exists` guard — see `collapse_profiles_to_argv`
                // (DL-179 F3): a multi-step rebuild must probe the SURVIVOR.
                collapse_profiles_to_argv(conn).await?;
            }
            // Unreachable while SCHEMA_VERSION == 11: every gap has a step above.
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
    // NOTE (sol r3 finding 1): NO auto-reap here. `settings.db` is NOT
    // single-process — a concurrent `hylla trust list` (or a second serve)
    // opening the same file must NOT clear a LIVE holder's in-flight ref, which a
    // boot reap would do (it cannot tell a crash-stale ref from a live one). A
    // stale `reserve_refs > 0` is left conservative-safe (it blocks the unbind
    // guard, so the binding is retained, never handed to a rival) and DIAGNOSABLE
    // via `trust_list`; the operator clears it with the EXPLICIT
    // [`crate::SettingsDb::trust_repair_stale_reserves`] repair. Lease-based
    // automatic repair = roadmap (docs/DEFERRED.md).
    Ok(())
}

/// EXPLICIT operator repair for the F2 first-write reserve refcount (sol r3
/// finding 1 — replaces the removed boot auto-reap). A `reserve_refs > 0` row
/// left after a CRASH permanently blocks rivals (the `reserve_refs = 0` unbind
/// guard in [`crate::SettingsDb::trust_release_write`] is unsatisfiable). This
/// clears every in-flight ref AND unbinds any root whose pin never became
/// durable (`bound_durable = 0`, no leg ever wrote under it), while KEEPING a
/// `bound_durable = 1` root pinned — that pin is a real, already-written claim.
///
/// UNLIKE the old boot reap, this is caller-INITIATED (`hylla trust repair`), so
/// it is the operator's assertion that NO live holder exists — never run
/// automatically where it could clobber a concurrent process's live ref. Returns
/// the row count cleared (0 = nothing stale). The columns are present because the
/// caller opened through [`migrate`] (>= v6).
pub(crate) async fn repair_stale_reserves(conn: &Connection) -> Result<u64, SettingsError> {
    let cleared = conn
        .execute(
            "UPDATE trusted_paths
                SET reserve_refs = 0,
                    artifact_id = CASE WHEN bound_durable = 0 THEN NULL ELSE artifact_id END
              WHERE reserve_refs > 0",
            (),
        )
        .await?;
    Ok(cleared)
}

#[cfg(test)]
mod tests {
    use libsql::Builder;

    use super::*;

    /// D4c/F2 upgrade path: a real v4-shaped db (base + trust + events + lsp,
    /// `user_version = 4`) carrying a pre-v5 `trusted_paths` row migrates UP
    /// through v5 AND v6 on `migrate` — the `artifact_id` column materializes,
    /// the legacy row SURVIVES with `artifact_id` NULL (a valid unbound root),
    /// and a second `migrate` is an idempotent no-op (no guarded ALTER
    /// double-fires).
    #[tokio::test]
    async fn v4_file_migrates_to_v6_row_survives_binding_null() {
        let db = Builder::new_local(":memory:").build().await.expect("build");
        let conn = db.connect().expect("connect");

        // Build a v4-shaped db directly (frozen DDL v1..v4 + stamp 4), then seed
        // a pre-v5 trusted_paths row WITHOUT an artifact_id column value.
        conn.execute_batch(DDL_V1).await.expect("v1");
        conn.execute_batch(DDL_V2).await.expect("v2");
        conn.execute_batch(DDL_V3).await.expect("v3");
        conn.execute_batch(DDL_V4).await.expect("v4");
        conn.execute_batch("PRAGMA user_version = 4")
            .await
            .expect("stamp 4");
        conn.execute(
            "INSERT INTO trusted_paths (path, kind, decision, decided_at)
             VALUES ('/legacy/repo', 'repo', 'trusted', '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("seed legacy row");

        migrate(&conn).await.expect("migrate 4 -> current");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        for col in ["artifact_id", "reserve_refs", "bound_durable"] {
            assert!(
                column_exists(&conn, "trusted_paths", col)
                    .await
                    .expect("col"),
                "v5/v6 added the {col} column"
            );
        }

        // Legacy row preserved: binding NULL, refs 0, not durable (the F2
        // defaults a pre-v6 row upgrades into).
        let mut rows = conn
            .query(
                "SELECT artifact_id, reserve_refs, bound_durable \
                 FROM trusted_paths WHERE path = '/legacy/repo'",
                (),
            )
            .await
            .expect("query");
        let row = rows.next().await.expect("next").expect("row exists");
        let bound: Option<String> = row.get(0).expect("artifact_id");
        let refs: i64 = row.get(1).expect("reserve_refs");
        let durable: i64 = row.get(2).expect("bound_durable");
        assert_eq!(bound, None, "legacy trusted root is unbound after upgrade");
        assert_eq!((refs, durable), (0, 0), "F2 columns default to 0");

        // Idempotent re-run: no guarded ALTER re-fires (would raise "duplicate
        // column"), so a second migrate is a clean no-op.
        migrate(&conn).await.expect("re-migrate is idempotent");
        assert_eq!(user_version(&conn).await.expect("uv2"), SCHEMA_VERSION);
    }

    /// F2 point-7 upgrade lock: a real v5-shaped db (`user_version = 5`, base +
    /// trust incl. `artifact_id`, no refcount columns) carrying a BOUND
    /// `trusted_paths` row migrates UP to v6 — the existing binding row (path +
    /// artifact_id) SURVIVES, `reserve_refs` defaults to `0`, and `bound_durable`
    /// backfills to `1` (a v5 binding was durable BY CONSTRUCTION — sol r3
    /// finding 5), so a later acquire+failure cycle can never unbind the
    /// historical pin.
    #[tokio::test]
    async fn v5_file_migrates_to_v6_bound_row_survives() {
        let db = Builder::new_local(":memory:").build().await.expect("build");
        let conn = db.connect().expect("connect");

        // Build a v5-shaped db directly (frozen DDL v1..v5 + stamp 5) and seed a
        // BOUND trusted row (artifact_id set) WITHOUT the v6 refcount columns.
        conn.execute_batch(DDL_V1).await.expect("v1");
        conn.execute_batch(DDL_V2).await.expect("v2");
        conn.execute_batch(DDL_V3).await.expect("v3");
        conn.execute_batch(DDL_V4).await.expect("v4");
        conn.execute_batch(DDL_V5).await.expect("v5");
        conn.execute_batch("PRAGMA user_version = 5")
            .await
            .expect("stamp 5");
        conn.execute(
            "INSERT INTO trusted_paths (path, kind, decision, artifact_id, decided_at)
             VALUES ('/legacy/bound', 'repo', 'trusted', 'github.com/me/A', '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("seed bound v5 row");

        migrate(&conn).await.expect("migrate 5 -> current");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);

        // Bound row survives; `reserve_refs` defaults to 0, but `bound_durable`
        // backfills to 1 — a v5 binding is a real prior claim, so it is durable by
        // construction (sol r3 finding 5), never left nondurable where a later
        // acquire+failure could unbind it.
        let mut rows = conn
            .query(
                "SELECT artifact_id, reserve_refs, bound_durable \
                 FROM trusted_paths WHERE path = '/legacy/bound'",
                (),
            )
            .await
            .expect("query");
        let row = rows.next().await.expect("next").expect("row exists");
        let bound: Option<String> = row.get(0).expect("artifact_id");
        let refs: i64 = row.get(1).expect("reserve_refs");
        let durable: i64 = row.get(2).expect("bound_durable");
        assert_eq!(
            bound.as_deref(),
            Some("github.com/me/A"),
            "binding survives"
        );
        assert_eq!(
            (refs, durable),
            (0, 1),
            "reserve_refs defaults 0; bound_durable backfills 1 for the existing binding"
        );
    }

    /// Finding 3 upgrade lock: a real v7-shaped db (`user_version = 7`) carrying a
    /// `gdd_sessions` pin row WITHOUT the `generation` column migrates UP to v8 —
    /// the column materializes, the legacy pin SURVIVES with `generation` backfilled
    /// to `0`, and a second `migrate` is an idempotent no-op (the guarded ALTER
    /// never double-fires).
    #[tokio::test]
    async fn v7_file_migrates_to_v8_pin_row_gains_generation() {
        let db = Builder::new_local(":memory:").build().await.expect("build");
        let conn = db.connect().expect("connect");

        conn.execute_batch(DDL_V1).await.expect("v1");
        conn.execute_batch(DDL_V2).await.expect("v2");
        conn.execute_batch(DDL_V3).await.expect("v3");
        conn.execute_batch(DDL_V4).await.expect("v4");
        conn.execute_batch(DDL_V5).await.expect("v5");
        conn.execute_batch(DDL_V6_REFS).await.expect("v6 refs");
        conn.execute_batch(DDL_V6_DURABLE)
            .await
            .expect("v6 durable");
        conn.execute_batch(DDL_V7).await.expect("v7");
        conn.execute_batch("PRAGMA user_version = 7")
            .await
            .expect("stamp 7");
        conn.execute(
            "INSERT INTO gdd_sessions (artifact_id, branch, band, session_id, shadow_id, bound_at)
             VALUES ('github.com/me/A', 'main', 1, 'sess-a', NULL, '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("seed legacy v7 pin");

        migrate(&conn).await.expect("migrate 7 -> current");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert!(
            column_exists(&conn, "gdd_sessions", "generation")
                .await
                .expect("col"),
            "v8 added the generation column"
        );

        let mut rows = conn
            .query(
                "SELECT session_id, generation FROM gdd_sessions \
                 WHERE artifact_id = 'github.com/me/A' AND branch = 'main' AND band = 1",
                (),
            )
            .await
            .expect("query");
        let row = rows.next().await.expect("next").expect("row exists");
        let session: Option<String> = row.get(0).expect("session_id");
        let generation: i64 = row.get(1).expect("generation");
        assert_eq!(session.as_deref(), Some("sess-a"), "legacy pin survives");
        assert_eq!(generation, 0, "generation backfills to 0 for a pre-v8 pin");

        migrate(&conn).await.expect("re-migrate is idempotent");
        assert_eq!(user_version(&conn).await.expect("uv2"), SCHEMA_VERSION);
    }

    /// DL-88 upgrade lock (acceptance d): a real v8-shaped db (`user_version = 8`, every table
    /// through `gdd_sessions.generation`) carrying pre-existing rows migrates UP to v9 —
    /// `usage_skills` MATERIALIZES additively, the pre-existing data is INTACT, and a second
    /// `migrate` is an idempotent no-op (the CREATE-IF-NOT-EXISTS never double-fails).
    #[tokio::test]
    async fn v8_file_migrates_to_v9_adds_usage_skills_data_intact() {
        let db = Builder::new_local(":memory:").build().await.expect("build");
        let conn = db.connect().expect("connect");

        for ddl in [
            DDL_V1,
            DDL_V2,
            DDL_V3,
            DDL_V4,
            DDL_V5,
            DDL_V6_REFS,
            DDL_V6_DURABLE,
            DDL_V7,
            DDL_V8,
        ] {
            conn.execute_batch(ddl).await.expect("v1..v8 ddl");
        }
        conn.execute_batch("PRAGMA user_version = 8")
            .await
            .expect("stamp 8");
        // Seed a pre-upgrade row in an unrelated table — must survive the additive step.
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) \
             VALUES ('probe', '\"kept\"', '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect("seed settings row");

        migrate(&conn).await.expect("migrate 8 -> current");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);

        // usage_skills now exists.
        let mut t = conn
            .query(
                "SELECT name FROM sqlite_master WHERE type='table' AND name='usage_skills'",
                (),
            )
            .await
            .expect("query master");
        assert!(
            t.next().await.expect("row").is_some(),
            "usage_skills created"
        );

        // Pre-existing data intact across the upgrade.
        let mut r = conn
            .query("SELECT value FROM settings WHERE key = 'probe'", ())
            .await
            .expect("query settings");
        let row = r.next().await.expect("next").expect("probe row survives");
        let value: String = row.get(0).expect("value");
        assert_eq!(value, "\"kept\"", "pre-v9 data preserved");

        migrate(&conn).await.expect("re-migrate is idempotent");
        assert_eq!(user_version(&conn).await.expect("uv2"), SCHEMA_VERSION);
    }

    /// Reads `PRAGMA secure_delete` back off a live connection. Deliberately
    /// INDEPENDENT of `enable_secure_delete`'s own read-back so the assertions
    /// below observe the connection, never the setter's return value.
    async fn read_secure_delete(conn: &Connection) -> i64 {
        let mut rows = conn
            .query("PRAGMA secure_delete", ())
            .await
            .expect("query secure_delete");
        let row = rows.next().await.expect("next").expect("pragma row");
        row.get(0).expect("secure_delete value")
    }

    /// Acceptance (1): a FILE-backed `SettingsDb::open` leaves the connection
    /// with `secure_delete = 1`. Asserts the OBSERVED pragma, never that the
    /// call merely returned `Ok` — the pragma is per-connection and off by
    /// default, so an un-read "success" would be vacuous evidence.
    #[tokio::test]
    async fn open_file_leaves_secure_delete_on() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = crate::SettingsDb::open(&path).await.expect("open");
        assert_eq!(read_secure_delete(db.conn()).await, 1);

        // Re-open: an ALREADY-CURRENT file skips every migration step, so this
        // is what proves the pragma precedes the `user_version` read.
        let db2 = crate::SettingsDb::open(&path).await.expect("re-open");
        assert_eq!(read_secure_delete(db2.conn()).await, 1);
    }

    /// Acceptance (2): same guarantee on the in-memory substrate.
    #[tokio::test]
    async fn open_in_memory_leaves_secure_delete_on() {
        let db = crate::SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(read_secure_delete(db.conn()).await, 1);
    }

    /// Builds a real v9-shaped in-memory db (every shipped DDL, stamped 9) —
    /// the exact substrate the v10 step will run against.
    async fn v9_conn() -> Connection {
        let db = Builder::new_local(":memory:").build().await.expect("build");
        let conn = db.connect().expect("connect");
        for ddl in [
            DDL_V1,
            DDL_V2,
            DDL_V3,
            DDL_V4,
            DDL_V5,
            DDL_V6_REFS,
            DDL_V6_DURABLE,
            DDL_V7,
            DDL_V8,
            DDL_V9,
        ] {
            conn.execute_batch(ddl).await.expect("v1..v9 ddl");
        }
        conn.execute_batch("PRAGMA user_version = 9")
            .await
            .expect("stamp 9");
        conn
    }

    /// Seeds one legacy `harness_profiles` row carrying `env`. `headless_cmd`
    /// EQUALS `cmd`, as every shipped default does — a divergent fixture is
    /// refused by the v11 collapse, so it would test the refusal, not the step
    /// under assertion.
    async fn seed_profile(conn: &Connection, prefix: &str, env: &str) {
        conn.execute(
            "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, env, cwd, config_dir, \
             mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, \
             updated_at) VALUES (?1, 'c', 'c', '[]', ?2, NULL, '/cfg', NULL, 'text', 1000, \
             'none', NULL, NULL, '2020-01-01T00:00:00Z')",
            [
                Value::Text(prefix.to_string()),
                Value::Text(env.to_string()),
            ],
        )
        .await
        .expect("seed profile");
    }

    /// Reads the marker back, or `None` when absent.
    async fn read_marker(conn: &Connection) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT value FROM settings WHERE key = 'migration.v10.env_dropped'",
                (),
            )
            .await
            .expect("query marker");
        rows.next()
            .await
            .expect("next")
            .map(|r| r.get::<String>(0).expect("marker value"))
    }

    /// d3.7 acceptance (a) + (b): union of two rows' KEYS, sorted + deduped;
    /// a second call is idempotent, and a pre-seeded name is MERGED not clobbered
    /// (a blind overwrite would drop an earlier partial run's harvest).
    #[tokio::test]
    async fn records_sorted_deduped_env_names_and_merges_idempotently() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
        seed_profile(&conn, "b", r#"{"B":"2","A":"9"}"#).await;

        record_dropped_env_names(&conn).await.expect("first pass");
        assert_eq!(read_marker(&conn).await.as_deref(), Some(r#"["A","B"]"#));

        record_dropped_env_names(&conn).await.expect("second pass");
        assert_eq!(
            read_marker(&conn).await.as_deref(),
            Some(r#"["A","B"]"#),
            "re-run must not duplicate"
        );

        conn.execute(
            "UPDATE settings SET value = '[\"Z\"]' WHERE key = 'migration.v10.env_dropped'",
            (),
        )
        .await
        .expect("seed prior marker");
        record_dropped_env_names(&conn).await.expect("merge pass");
        assert_eq!(
            read_marker(&conn).await.as_deref(),
            Some(r#"["A","B","Z"]"#),
            "prior names must survive"
        );
    }

    /// d3.7 acceptance (d): NO VALUE LEAK. The marker's bytes contain none of
    /// the seeded env VALUES — the security property this node exists for.
    #[tokio::test]
    async fn marker_never_contains_env_values() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
        seed_profile(&conn, "b", r#"{"B":"2","A":"9"}"#).await;

        record_dropped_env_names(&conn).await.expect("record");
        let marker = read_marker(&conn).await.expect("marker");
        for leaked in ["1", "2", "9"] {
            assert!(
                !marker.contains(leaked),
                "value {leaked} leaked into marker {marker}"
            );
        }
    }

    /// d3.7 acceptance (c): REPLAY tolerance. After the v10 DROP the call is a
    /// no-op `Ok` and leaves an existing marker byte-identical — a crash between
    /// the DROP and its `user_version` stamp re-enters this step.
    #[tokio::test]
    async fn dropped_env_column_replays_as_noop() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
        record_dropped_env_names(&conn).await.expect("record");
        let before = read_marker(&conn).await.expect("marker");

        conn.execute_batch("ALTER TABLE harness_profiles DROP COLUMN env")
            .await
            .expect("drop env");
        record_dropped_env_names(&conn).await.expect("replay is Ok");
        assert_eq!(read_marker(&conn).await.as_deref(), Some(before.as_str()));
    }

    /// d3.7 acceptance (e): empty `env` maps contribute nothing and create NO
    /// vacuous marker row.
    #[tokio::test]
    async fn empty_env_maps_write_no_marker() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", "{}").await;
        seed_profile(&conn, "b", "{}").await;

        record_dropped_env_names(&conn).await.expect("record");
        assert!(read_marker(&conn).await.is_none(), "no marker warranted");
    }

    /// Writes a raw `migration.v10.env_dropped` row — the hostile-input seam.
    /// `setting_set` admits any `json_valid` value, so this models a real user
    /// row, not an invented shape.
    async fn seed_marker(conn: &Connection, value: &str) {
        conn.execute(
            "INSERT INTO settings (key, value, updated_at) VALUES \
             ('migration.v10.env_dropped', ?1, '2020-01-01T00:00:00Z')",
            [Value::Text(value.to_string())],
        )
        .await
        .expect("seed marker");
    }

    /// d3.15 acceptance (a). Sol's EXECUTED attack, verbatim: a pre-existing
    /// marker of `[9876543210]` used to make `Vec<String>` decoding fail, and
    /// the `?` carried `invalid type: integer '9876543210', expected a string`
    /// out of production `SettingsDb::open` — leaking the row's content AND
    /// aborting the migration BEFORE the DROP, so the plaintext `env` column
    /// stayed on disk. A real FILE through the production open path, because
    /// the abort was observed there.
    ///
    /// GOES RED on a pre-fix tree: `open` returns `Err` and nothing reaches v10.
    #[tokio::test]
    async fn hostile_prior_marker_cannot_abort_the_v10_migration() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        {
            let raw = Builder::new_local(path.as_std_path())
                .build()
                .await
                .expect("build v9 file");
            let conn = raw.connect().expect("connect");
            for ddl in [
                DDL_V1,
                DDL_V2,
                DDL_V3,
                DDL_V4,
                DDL_V5,
                DDL_V6_REFS,
                DDL_V6_DURABLE,
                DDL_V7,
                DDL_V8,
                DDL_V9,
            ] {
                conn.execute_batch(ddl).await.expect("v1..v9 ddl");
            }
            conn.execute_batch("PRAGMA user_version = 9")
                .await
                .expect("stamp 9");
            seed_profile(&conn, "a", r#"{"KEEP_ME":"s3cret"}"#).await;
            seed_marker(&conn, "[9876543210]").await;
        }

        let db = match crate::SettingsDb::open(&path).await {
            Ok(db) => db,
            Err(err) => panic!("hostile marker aborted the migration: {err}"),
        };
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let cols = profile_columns(db.conn()).await;
        assert!(
            !cols.iter().any(|(name, _)| name == "env"),
            "DROP skipped — secret still on disk: {cols:?}"
        );
        let marker = read_marker(db.conn()).await.expect("marker");
        assert!(marker.contains("KEEP_ME"), "harvest lost: {marker}");
        assert!(
            !marker.contains("9876543210"),
            "hostile content re-emitted: {marker}"
        );
        assert!(!marker.contains("s3cret"), "VALUE leaked: {marker}");
    }

    /// d3.15 acceptance (b): a marker that is valid JSON but NOT an array is
    /// treated as EMPTY — `migrate` still reaches v10 and still drops `env`.
    /// Both shapes pass the `json_valid` CHECK, so both are reachable.
    #[tokio::test]
    async fn non_array_prior_marker_still_completes_the_migration() {
        for value in [r#"{"a":1}"#, r#""hello""#] {
            let conn = v9_conn().await;
            seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
            seed_marker(&conn, value).await;

            migrate(&conn).await.expect("migrate must not abort");
            assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
            assert!(
                !column_exists(&conn, "harness_profiles", "env")
                    .await
                    .expect("probe"),
                "env survived for marker {value}"
            );
        }
    }

    /// d3.15 acceptance (c): mixed array — JSON strings are KEPT, non-strings
    /// DROPPED SILENTLY, harvested names still merged.
    #[tokio::test]
    async fn mixed_prior_marker_keeps_strings_and_drops_non_strings() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"A":"1"}"#).await;
        seed_marker(&conn, r#"["KEEP_ME", 42, {"x":1}]"#).await;

        record_dropped_env_names(&conn).await.expect("record");
        let marker = read_marker(&conn).await.expect("marker");
        assert_eq!(marker, r#"["A","KEEP_ME"]"#, "unexpected marker {marker}");
    }

    /// Column names of `harness_profiles`, in `PRAGMA table_info` order, paired
    /// with each column's `pk` flag.
    async fn profile_columns(conn: &Connection) -> Vec<(String, i64)> {
        let mut rows = conn
            .query("PRAGMA table_info(harness_profiles)", ())
            .await
            .expect("table_info");
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.expect("next") {
            out.push((row.get(1).expect("name"), row.get(5).expect("pk")));
        }
        out
    }

    /// d3.8 acceptance (a): the v10 DDL takes `harness_profiles` 14 -> 13
    /// columns with `env` GONE, while the table rewrite `DROP COLUMN` performs
    /// preserves the `prefix` PK and the `timeout_ms > 0` CHECK (a lost CHECK
    /// would be a silent constraint regression, invisible to a column count).
    #[tokio::test]
    async fn v10_ddl_drops_env_keeping_pk_and_checks() {
        let conn = v9_conn().await;
        assert_eq!(profile_columns(&conn).await.len(), 14, "v9 shape");

        conn.execute_batch(DDL_V10_DROP_ENV)
            .await
            .expect("drop env");

        let cols = profile_columns(&conn).await;
        assert_eq!(cols.len(), 13, "14 -> 13 columns");
        assert!(
            !cols.iter().any(|(name, _)| name == "env"),
            "env column absent: {cols:?}"
        );
        assert!(
            cols.iter().any(|(name, pk)| name == "prefix" && *pk == 1),
            "prefix PK survives: {cols:?}"
        );
        conn.execute(
            "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, cwd, config_dir, \
             mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, \
             updated_at) VALUES ('bad', 'c', 'h', '[]', NULL, '/cfg', NULL, 'text', 0, 'none', \
             NULL, NULL, '2020-01-01T00:00:00Z')",
            (),
        )
        .await
        .expect_err("timeout_ms > 0 CHECK survives the rewrite");
    }

    /// d3.8 acceptance (b) — the M5 lock. The GUARDED step is replay-safe: a
    /// second pass over an already-dropped column is a clean no-op, never the
    /// measured bare-ALTER `no such column: "env"`
    /// (`docs/evidence/D2A_V10_DELETE_MODE.txt` M5). Invokes the guard directly
    /// rather than via `migrate`, to assert REPLAY over a v9 fixture — `migrate`
    /// itself now reaches the arm exactly once at `SCHEMA_VERSION == 10`.
    #[tokio::test]
    async fn v10_guarded_drop_replays_as_noop() {
        let conn = v9_conn().await;
        for pass in 1..=2 {
            if column_exists(&conn, "harness_profiles", "env")
                .await
                .expect("probe")
            {
                conn.execute_batch(DDL_V10_DROP_ENV)
                    .await
                    .unwrap_or_else(|e| panic!("pass {pass} must not error: {e}"));
            }
        }
        assert_eq!(
            profile_columns(&conn).await.len(),
            13,
            "still 13 after replay"
        );
    }

    /// Opens a REAL file-backed db through the production `SettingsDb::open`
    /// — in-memory dbs have different journal behaviour, so checkpoint claims
    /// must be made on a file. STALE NAME since d3.10: at
    /// `SCHEMA_VERSION == 10` the file lands at v10 with `env` already dropped,
    /// so callers asserting a pre-drop shape are red until d3.11.
    async fn v9_file_db(dir: &tempfile::TempDir) -> crate::SettingsDb {
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        crate::SettingsDb::open(&path).await.expect("open")
    }

    /// Effective `journal_mode`. A FUNCTION, not an inline read, so the row
    /// iterator is dropped: a still-live `libsql::Rows` keeps its statement
    /// open and makes a later checkpoint fail `SQLITE_LOCKED(6) database table
    /// is locked` — measured while writing this test.
    async fn journal_mode(conn: &Connection) -> String {
        let mut rows = conn
            .query("PRAGMA journal_mode", ())
            .await
            .expect("journal_mode");
        let row = rows.next().await.expect("next").expect("pragma row");
        row.get(0).expect("mode")
    }

    /// Raw `PRAGMA wal_checkpoint(TRUNCATE)` busy code, read INDEPENDENTLY of
    /// `checkpoint_truncate` so the assertion observes the pragma, not the
    /// wrapper's return value.
    async fn raw_checkpoint_busy(conn: &Connection) -> i64 {
        let mut rows = conn
            .query("PRAGMA wal_checkpoint(TRUNCATE)", ())
            .await
            .expect("checkpoint");
        let row = rows.next().await.expect("next").expect("pragma row");
        row.get(0).expect("busy")
    }

    /// d3.9 acceptance (a) + (b): on a real FILE-backed db the checkpoint
    /// returns `busy == 0` (M2), and a second call is a clean no-op.
    #[tokio::test]
    async fn checkpoint_truncate_is_not_busy_and_replays_clean() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = v9_file_db(&dir).await;

        checkpoint_truncate(db.conn()).await.expect("first");
        assert_eq!(raw_checkpoint_busy(db.conn()).await, 0, "M2 busy=0");
        checkpoint_truncate(db.conn())
            .await
            .expect("second is a clean no-op");
    }

    /// d3.9 acceptance (c): the whole v10 sequence — `secure_delete ON` ->
    /// guarded DROP -> unconditional checkpoint — completes with no error in
    /// the EFFECTIVE production journal mode, which is asserted here rather
    /// than assumed (M1: `journal_mode=delete` through real `SettingsDb::open`;
    /// nothing in this crate sets it, so a libsql default flip would silently
    /// change what the checkpoint means).
    #[tokio::test]
    async fn v10_sequence_completes_in_the_shipped_journal_mode() {
        let dir = tempfile::tempdir().expect("tempdir");
        let db = v9_file_db(&dir).await;
        let conn = db.conn();

        assert_eq!(journal_mode(conn).await, "delete", "M1: shipped mode");

        enable_secure_delete(conn).await.expect("secure_delete ON");
        if column_exists(conn, "harness_profiles", "env")
            .await
            .expect("probe")
        {
            conn.execute_batch(DDL_V10_DROP_ENV).await.expect("drop");
        }
        checkpoint_truncate(conn)
            .await
            .expect("checkpoint after drop");
        assert!(
            !column_exists(conn, "harness_profiles", "env")
                .await
                .expect("probe2"),
            "env gone after the sequence"
        );
    }

    /// The 11 `harness_profiles` columns in v11 order (the four split columns
    /// collapsed to `name` + `argv`). A STRUCT, not a tuple: std's
    /// `Debug`/`PartialEq` impls stop at 12 elements, and a field-named diff is
    /// what makes a salvage mismatch readable. `cwd`/`mcp_seed`/`api_*` are
    /// NULLable, hence `Option<String>`.
    #[derive(Debug, PartialEq, Eq)]
    struct ProfileRow {
        name: String,
        argv: String,
        cwd: Option<String>,
        config_dir: String,
        mcp_seed: Option<String>,
        output_mode: String,
        timeout_ms: i64,
        api_auth_mode: String,
        api_key_env_var: Option<String>,
        api_base_url: Option<String>,
        updated_at: String,
    }

    /// Reads one profile back through the v11 column list.
    async fn read_profile_row(conn: &Connection, name: &str) -> ProfileRow {
        let mut rows = conn
            .query(
                "SELECT name, argv, cwd, config_dir, mcp_seed, output_mode, \
                 timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at \
                 FROM harness_profiles WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .expect("query profile");
        let row = rows
            .next()
            .await
            .expect("next")
            .expect("profile row exists");
        ProfileRow {
            name: row.get(0).expect("name"),
            argv: row.get(1).expect("argv"),
            cwd: row.get(2).expect("cwd"),
            config_dir: row.get(3).expect("config_dir"),
            mcp_seed: row.get(4).expect("mcp_seed"),
            output_mode: row.get(5).expect("output_mode"),
            timeout_ms: row.get(6).expect("timeout_ms"),
            api_auth_mode: row.get(7).expect("api_auth_mode"),
            api_key_env_var: row.get(8).expect("api_key_env_var"),
            api_base_url: row.get(9).expect("api_base_url"),
            updated_at: row.get(10).expect("updated_at"),
        }
    }

    /// d3.12 test 1 — THE END-TO-END v10 LOCK, and the restoration of the
    /// legacy-plaintext coverage d3.11 had to delete (`read_path_ignores_legacy_
    /// env_column`: its raw INSERT of an `env` value is a hard SQL error once the
    /// column is gone, so only a real v9-shaped db migrated FORWARD can still
    /// exercise legacy data).
    ///
    /// A v9 db carrying one profile with a plaintext `OPENROUTER_API_KEY` value
    /// and DISTINCT values in all 13 surviving columns migrates to v10: version
    /// stamped, `env` gone, NAME harvested, VALUE absent, and every other column
    /// byte-identical. Salvage is asserted by VALUE, never by a column count — a
    /// migration that replaced the row with a shipped default would satisfy a
    /// count, hence the explicit `prefix != "claude"` check.
    ///
    /// FAILS on a pre-d3.10 tree by construction: at `SCHEMA_VERSION == 9` the
    /// `9 =>` arm never runs, so `migrate` stamps 9 (not 10), `env` survives, and
    /// `migration.v10.env_dropped` is never written.
    #[tokio::test]
    async fn v9_file_migrates_to_v10_env_column_dropped_names_recorded() {
        let conn = v9_conn().await;
        conn.execute_batch(
            r#"INSERT INTO harness_profiles (
                 prefix, cmd, headless_cmd, args, env, cwd, config_dir, mcp_seed,
                 output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at
               ) VALUES (
                 'legacy-omp', 'omp-cmd', 'omp-cmd', '["--flag","--two"]',
                 '{"OPENROUTER_API_KEY":"sk-d3p12-unique-plaintext"}',
                 '/legacy/cwd', '/legacy/cfg', '{"mcpServers":{}}',
                 'jsonl', 4242, 'api_key', 'OPENROUTER_API_KEY',
                 'https://legacy.example/v1', '2019-05-06T07:08:09Z'
               )"#,
        )
        .await
        .expect("seed legacy v9 profile");

        migrate(&conn).await.expect("migrate 9 -> current");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        let cols = profile_columns(&conn).await;
        assert!(
            !cols.iter().any(|(name, _)| name == "env"),
            "env absent from table_info: {cols:?}"
        );

        let marker = read_marker(&conn).await.expect("marker written");
        assert!(
            marker.contains("OPENROUTER_API_KEY"),
            "harvested NAME missing from marker {marker}"
        );
        assert!(
            !marker.contains("sk-d3p12-unique-plaintext"),
            "plaintext VALUE leaked into marker {marker}"
        );

        let got = read_profile_row(&conn, "legacy-omp").await;
        assert_eq!(
            got,
            ProfileRow {
                name: "legacy-omp".to_string(),
                argv: r#"["omp-cmd","--flag","--two"]"#.to_string(),
                cwd: Some("/legacy/cwd".to_string()),
                config_dir: "/legacy/cfg".to_string(),
                mcp_seed: Some(r#"{"mcpServers":{}}"#.to_string()),
                output_mode: "jsonl".to_string(),
                timeout_ms: 4242,
                api_auth_mode: "api_key".to_string(),
                api_key_env_var: Some("OPENROUTER_API_KEY".to_string()),
                api_base_url: Some("https://legacy.example/v1".to_string()),
                updated_at: "2019-05-06T07:08:09Z".to_string(),
            },
            "every non-secret column survives the v10 DROP COLUMN + v11 rebuild byte-for-byte"
        );
        assert_ne!(
            got.name, "claude",
            "the fixture row survived; it was not replaced by a shipped default"
        );
    }

    /// d3.12 test 2 — CRASH REPLAY. The v10 DDL and its `user_version` stamp are
    /// separate autocommits, so a crash between them re-enters the `9 =>` arm with
    /// `env` already gone. Simulated by dropping the column while leaving the
    /// stamp at 9. `migrate` must return `Ok` (never the measured bare-ALTER
    /// `no such column: "env"`), reach 10, and leave the already-harvested marker
    /// byte-identical — a re-harvest over a missing column would clobber it.
    #[tokio::test]
    async fn v10_migration_replays_after_crash_between_drop_and_stamp() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"OPENROUTER_API_KEY":"sk-crash"}"#).await;
        record_dropped_env_names(&conn)
            .await
            .expect("pre-crash harvest");
        let before = read_marker(&conn).await.expect("marker");

        // Crash point: DDL applied, stamp never landed.
        conn.execute_batch(DDL_V10_DROP_ENV)
            .await
            .expect("drop env");
        assert_eq!(user_version(&conn).await.expect("uv"), 9, "stamp still 9");

        migrate(&conn)
            .await
            .expect("replay must be Ok, not `no such column`");
        assert_eq!(user_version(&conn).await.expect("uv2"), SCHEMA_VERSION);
        assert_eq!(
            read_marker(&conn).await.as_deref(),
            Some(before.as_str()),
            "marker unchanged by the replay"
        );
    }

    /// d3.12 test 3 — a second `migrate` over an already-v10 db is a clean no-op:
    /// no unguarded ALTER re-fires, and the marker is not rewritten.
    #[tokio::test]
    async fn v10_migration_is_idempotent() {
        let conn = v9_conn().await;
        seed_profile(&conn, "a", r#"{"OPENROUTER_API_KEY":"sk-idem"}"#).await;

        migrate(&conn).await.expect("first migrate");
        let after_first = read_marker(&conn).await.expect("marker");

        migrate(&conn).await.expect("second migrate is a no-op");
        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert_eq!(
            profile_columns(&conn).await.len(),
            11,
            "v11 shape unchanged"
        );
        assert_eq!(
            read_marker(&conn).await.as_deref(),
            Some(after_first.as_str())
        );
    }

    /// d3.12 test 5 — ZERO ELIGIBLE. A v9 db with NO `harness_profiles` rows
    /// migrates to 10 and writes NO `migration.v10.env_dropped` row. An empty
    /// marker would be a false durable claim that names were erased.
    #[tokio::test]
    async fn zero_eligible_v9_migrates_to_v10_with_no_marker() {
        let conn = v9_conn().await;

        migrate(&conn).await.expect("migrate 9 -> current");

        assert_eq!(user_version(&conn).await.expect("uv"), SCHEMA_VERSION);
        assert!(
            !profile_columns(&conn)
                .await
                .iter()
                .any(|(name, _)| name == "env"),
            "env still dropped on an empty table"
        );
        assert!(
            read_marker(&conn).await.is_none(),
            "no rows harvested, so no marker may be claimed"
        );
    }

    /// The four artifacts SQLite may write beside a `settings.db`. Scanned
    /// UNCONDITIONALLY by [`scan_artifacts`] — an absent sidecar is
    /// `found = false`, never a skip.
    const DISK_ARTIFACTS: [&str; 4] = [
        "settings.db",
        "settings.db-wal",
        "settings.db-shm",
        "settings.db-journal",
    ];

    /// `(sentinel_found, control_found, rendered)` across all four artifacts.
    /// Naive whole-buffer scan: a line/UTF-8 reader would skip the freelist and
    /// overflow-page residue where a dropped secret would actually survive.
    fn scan_artifacts(
        dir: &std::path::Path,
        sentinel: &str,
        control: &str,
    ) -> (bool, bool, String) {
        let mut hit = false;
        let mut ctl = false;
        let mut rendered = Vec::new();
        for name in DISK_ARTIFACTS {
            let (s, c, size) = match std::fs::read(dir.join(name)) {
                Ok(b) => (
                    b.windows(sentinel.len()).any(|w| w == sentinel.as_bytes()),
                    b.windows(control.len()).any(|w| w == control.as_bytes()),
                    i64::try_from(b.len()).unwrap_or(i64::MAX),
                ),
                Err(_) => (false, false, -1),
            };
            hit |= s;
            ctl |= c;
            rendered.push(format!("file={name} sentinel={s} control={c} size={size}"));
        }
        (hit, ctl, rendered.join(" | "))
    }

    /// d3.14 case (B) — THE ERASURE LOCK, and the permanent replacement for the
    /// one-shot probe artifact `docs/evidence/D2A_V10_DELETE_MODE.txt`.
    ///
    /// A REAL v9 FILE (frozen `DDL_V1..DDL_V9`, stamped 9 — private, hence
    /// in-crate) carrying a plaintext env VALUE is migrated by the production
    /// `SettingsDb::open`, and the value's bytes are then absent from
    /// `settings.db` AND all three sidecars, while a non-secret salvaged column
    /// is still findable.
    ///
    /// NON-VACUITY, three ways: the PRE-migration scan asserts the sentinel IS
    /// on disk (a broken fixture goes red before the claim is made); the value is
    /// ≥100 KB with the sentinel MID-value so it lands in overflow pages rather
    /// than whatever page a scrub happens to touch; and `api_base_url` is a
    /// positive control that must survive the same grep. The control is NOT
    /// `OPENROUTER_API_KEY` — that NAME is also written into
    /// `migration.v10.env_dropped`, so a name-based control could be satisfied by
    /// the marker row alone.
    ///
    /// GOES RED on a pre-fix tree: at `SCHEMA_VERSION = 9` the `9 =>` arm never
    /// runs, `env` survives, and the post-migration scan finds the sentinel.
    #[tokio::test]
    async fn v9_file_upgrade_erases_env_value_from_disk() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock >= epoch")
            .as_nanos();
        // Dep-free uniqueness: `uuid` is not a dependency.
        let sentinel = format!("sk-PROBE-{nanos}");
        let control = format!("https://d2a-ctl-{nanos}.example/v1");
        let filler = "f".repeat(50_000);
        let value = format!("{filler}{sentinel}{filler}");

        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");

        // A v9 FILE, not `v9_conn()`'s `:memory:` — zero bytes reach disk there,
        // which is exactly why no shipped test could grep the artifacts.
        {
            let raw = Builder::new_local(path.as_std_path())
                .build()
                .await
                .expect("build v9 file");
            let conn = raw.connect().expect("connect");
            for ddl in [
                DDL_V1,
                DDL_V2,
                DDL_V3,
                DDL_V4,
                DDL_V5,
                DDL_V6_REFS,
                DDL_V6_DURABLE,
                DDL_V7,
                DDL_V8,
                DDL_V9,
            ] {
                conn.execute_batch(ddl).await.expect("v1..v9 ddl");
            }
            conn.execute_batch("PRAGMA user_version = 9")
                .await
                .expect("stamp 9");
            let env = serde_json::json!({ "OPENROUTER_API_KEY": value }).to_string();
            conn.execute(
                "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, env, cwd, \
                 config_dir, mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, \
                 api_base_url, updated_at) VALUES ('legacy', 'c', 'c', '[]', ?1, '/legacy/cwd', \
                 '/cfg', NULL, 'jsonl', 4242, 'api_key', 'OPENROUTER_API_KEY', ?2, \
                 '2019-05-06T07:08:09Z')",
                [Value::Text(env), Value::Text(control.clone())],
            )
            .await
            .expect("seed legacy env value");
        }

        let (pre_hit, pre_ctl, pre) = scan_artifacts(dir.path(), &sentinel, &control);
        assert!(pre_hit, "fixture never reached disk — vacuous probe: {pre}");
        assert!(pre_ctl, "control never reached disk: {pre}");

        let db = crate::SettingsDb::open(&path)
            .await
            .expect("migrate 9 -> current");
        assert_eq!(user_version(db.conn()).await.expect("uv"), SCHEMA_VERSION);
        let cols = profile_columns(db.conn()).await;
        assert!(
            !cols.iter().any(|(name, _)| name == "env"),
            "env column survived: {cols:?}"
        );
        let marker = read_marker(db.conn()).await.expect("marker written");
        assert!(marker.contains("OPENROUTER_API_KEY"), "NAME not harvested");
        assert!(!marker.contains(&sentinel), "VALUE leaked into marker");
        let got = read_profile_row(db.conn(), "legacy").await;
        assert_eq!(got.api_base_url.as_deref(), Some(control.as_str()));
        assert_eq!(got.cwd.as_deref(), Some("/legacy/cwd"));
        assert_eq!(got.timeout_ms, 4242);
        drop(db); // close BEFORE the grep: pending journal state must be settled.

        let (hit, ctl, post) = scan_artifacts(dir.path(), &sentinel, &control);
        assert!(ctl, "POSITIVE CONTROL gone — the grep is broken: {post}");
        assert!(!hit, "env VALUE still on disk after v10: {post}");

        // Co-located with the grep: a switch to WAL relocates bytes into
        // sidecars, and a stale artifact list would turn "not found" into a
        // vacuous pass. Re-audit DISK_ARTIFACTS before changing this. Opened
        // AFTER the grep so the probe cannot create what it would measure.
        let probe = Builder::new_local(path.as_std_path())
            .build()
            .await
            .expect("probe build");
        let probe_conn = probe.connect().expect("probe connect");
        assert_eq!(
            journal_mode(&probe_conn).await,
            "delete",
            "shipped journal mode changed; re-audit DISK_ARTIFACTS: {post}"
        );
    }

    /// A REAL FILE-backed v10 db (frozen `DDL_V1..DDL_V9` + the v10 `env` drop,
    /// stamped 10) — the exact substrate the v11 step runs against. FILE, never
    /// `:memory:`: an in-memory fixture writes zero bytes and cannot exercise
    /// the transaction/rename semantics this step rests on.
    async fn v10_file_conn(dir: &tempfile::TempDir) -> Connection {
        let db = Builder::new_local(dir.path().join("settings.db"))
            .build()
            .await
            .expect("build v10 file");
        let conn = db.connect().expect("connect");
        for ddl in [
            DDL_V1,
            DDL_V2,
            DDL_V3,
            DDL_V4,
            DDL_V5,
            DDL_V6_REFS,
            DDL_V6_DURABLE,
            DDL_V7,
            DDL_V8,
            DDL_V9,
        ] {
            conn.execute_batch(ddl).await.expect("v1..v9 ddl");
        }
        conn.execute_batch(DDL_V10_DROP_ENV).await.expect("v10");
        conn.execute_batch("PRAGMA user_version = 10")
            .await
            .expect("stamp 10");
        conn
    }

    /// Seeds one v10-shaped `harness_profiles` row (post-`env`-drop columns).
    async fn seed_v10_profile(conn: &Connection, prefix: &str, cmd: &str, hl: &str, args: &str) {
        conn.execute(
            "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, cwd, config_dir, \
             mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, \
             updated_at) VALUES (?1, ?2, ?3, ?4, NULL, '/cfg', NULL, 'json', 120000, \
             'subscription', NULL, NULL, '2020-01-01T00:00:00Z')",
            [
                Value::Text(prefix.to_string()),
                Value::Text(cmd.to_string()),
                Value::Text(hl.to_string()),
                Value::Text(args.to_string()),
            ],
        )
        .await
        .expect("seed v10 profile");
    }

    /// Seeds one v10-shaped row carrying `api_key_env_var` verbatim.
    async fn seed_v10_key_var(conn: &Connection, prefix: &str, key_var: Option<&str>) {
        conn.execute(
            "INSERT INTO harness_profiles (prefix, cmd, headless_cmd, args, cwd, config_dir, \
             mcp_seed, output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, \
             updated_at) VALUES (?1, 'claude', 'claude', '[\"-p\"]', NULL, '/cfg', NULL, 'json', \
             120000, 'api_key', ?2, NULL, '2020-01-01T00:00:00Z')",
            [
                Value::Text(prefix.to_string()),
                key_var.map_or(Value::Null, |k| Value::Text(k.to_string())),
            ],
        )
        .await
        .expect("seed v10 key_var row");
    }

    /// One row's `api_key_env_var` by v11 PK.
    async fn read_key_var(conn: &Connection, name: &str) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT api_key_env_var FROM harness_profiles WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .expect("query key_var");
        rows.next()
            .await
            .expect("next")
            .expect("row present")
            .get::<Option<String>>(0)
            .expect("key_var")
    }

    /// MD-17b-r2: a v10 row whose `api_key_env_var` holds a PASTED CREDENTIAL
    /// must not migrate forward. The rebuild refuses naming the ROW, the
    /// credential appears nowhere in the rendering, and the file stays on v10
    /// with no staging table — never a silent drop or blank of the column.
    #[tokio::test]
    async fn v11_refuses_a_pasted_credential_in_api_key_env_var() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        let pasted = format!("sk-proj-{}", "aB3xQ7".repeat(10));
        assert_eq!(pasted.len(), 68, "fixture must exceed EnvVarName::MAX_LEN");
        seed_v10_key_var(&conn, "leaky", Some(&pasted)).await;

        let err = migrate(&conn).await.expect_err("must refuse");
        let msg = format!("{err}");

        assert!(
            matches!(err, SettingsError::StoredApiKeyEnvVarInvalid { .. }),
            "untyped refusal: {msg}"
        );
        // The QUOTED rendering, not containment: a message that omitted the row
        // field entirely would still contain a short name as a substring of its
        // own prose.
        assert!(
            msg.contains("row \"leaky\""),
            "offending row unnamed: {msg}"
        );
        assert!(
            !msg.contains(&pasted),
            "CREDENTIAL LEAKED into error: {msg}"
        );
        assert_eq!(profile_column_list(&conn).await, V10_COLUMNS);
        assert!(
            !table_present(&conn, "harness_profiles_v11").await,
            "orphan staging table left behind"
        );

        // A FRESH observer on the same path: the migrating handle stays bound to
        // whatever it opened and cannot tell an uncommitted stamp from a
        // committed one.
        drop(conn);
        let reopened_db = Builder::new_local(dir.path().join("settings.db"))
            .build()
            .await
            .expect("reopen v10 file");
        let reopened = reopened_db.connect().expect("reopen connect");
        assert_eq!(user_version(&reopened).await.expect("uv"), 10, "no stamp");
    }

    /// One paste can populate a v10 row's PK and its `api_key_env_var` alike —
    /// nothing validated either when the row was written, which is why the
    /// refusal exists. So the argument most likely to BE the credential is the
    /// one the refusal names, and it must survive NO rendering a caller reaches.
    #[tokio::test]
    async fn v11_refusal_redacts_a_row_prefix_that_is_itself_the_credential() {
        // CHARACTER CLASS, not length: a fixture past MAX_LEN is refused by a
        // rule that never inspects the prefix, so it would pass while the
        // prefix leaked.
        let pasted = format!("sk-proj-{}", "aB3xQ7".repeat(5));
        assert!(
            pasted.len() <= EnvVarName::MAX_LEN,
            "fixture must be refused on character class, not length"
        );

        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_key_var(&conn, &pasted, Some(&pasted)).await;

        let err = migrate(&conn).await.expect_err("must refuse");

        let mut renderings = format!("{err}|{err:#}|{err:?}|{err:#?}");
        let mut link: Option<&(dyn std::error::Error + 'static)> = std::error::Error::source(&err);
        while let Some(e) = link {
            renderings.push_str(&format!("|{e}|{e:#}|{e:?}|{e:#?}"));
            link = e.source();
        }
        assert!(
            !renderings.contains(&pasted),
            "CREDENTIAL LEAKED into the migration refusal: {renderings}"
        );

        // Guard: the migration still aborts with ZERO mutation. Redaction must
        // not become a licence to carry the row forward.
        assert_eq!(profile_column_list(&conn).await, V10_COLUMNS);
        assert!(
            !table_present(&conn, "harness_profiles_v11").await,
            "orphan staging table left behind"
        );
        assert_eq!(
            read_v10_key_var(&conn, &pasted).await.as_deref(),
            Some(pasted.as_str()),
            "row was dropped, blanked or quarantined"
        );
        drop(conn);
        let reopened_db = Builder::new_local(dir.path().join("settings.db"))
            .build()
            .await
            .expect("reopen v10 file");
        let reopened = reopened_db.connect().expect("reopen connect");
        assert_eq!(user_version(&reopened).await.expect("uv"), 10, "no stamp");
    }

    /// Guard: an ORDINARY row prefix is not redacted, so an operator still
    /// learns which row choked the migration. EQUALITY, not containment — a
    /// wholesale `<undisclosed>` contains no row name at all.
    #[tokio::test]
    async fn v11_refusal_names_an_ordinary_row_prefix_verbatim() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_key_var(&conn, "leaky", Some("sk-proj-aB3xQ7aB3xQ7")).await;

        let err = migrate(&conn).await.expect_err("must refuse");

        match err {
            SettingsError::StoredApiKeyEnvVarInvalid { name, .. } => assert_eq!(name, "leaky"),
            other => panic!("untyped refusal: {other}"),
        }
    }

    /// One row's `api_key_env_var` by v10 PK.
    async fn read_v10_key_var(conn: &Connection, prefix: &str) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT api_key_env_var FROM harness_profiles WHERE prefix = ?1",
                [Value::Text(prefix.to_string())],
            )
            .await
            .expect("query v10 key_var");
        rows.next()
            .await
            .expect("next")
            .expect("row present")
            .get::<Option<String>>(0)
            .expect("key_var")
    }

    /// The CONTROL: a guard that refuses everything satisfies the refusal test
    /// and fails here. A valid NAME and a NULL both migrate to v11 intact.
    #[tokio::test]
    async fn v11_carries_valid_and_null_api_key_env_var_forward() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_key_var(&conn, "named", Some("ANTHROPIC_API_KEY")).await;
        seed_v10_key_var(&conn, "unset", None).await;

        migrate(&conn).await.expect("valid names must migrate");

        assert_eq!(user_version(&conn).await.expect("uv"), 11);
        assert_eq!(
            read_key_var(&conn, "named").await.as_deref(),
            Some("ANTHROPIC_API_KEY")
        );
        assert_eq!(read_key_var(&conn, "unset").await, None);
    }

    /// Comma-joined `harness_profiles` column names, in `table_info` order.
    async fn profile_column_list(conn: &Connection) -> String {
        profile_columns(conn)
            .await
            .into_iter()
            .map(|(name, _)| name)
            .collect::<Vec<_>>()
            .join(",")
    }

    /// True iff `table` exists in `sqlite_master`.
    async fn table_present(conn: &Connection, table: &str) -> bool {
        let mut rows = conn
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = ?1",
                [Value::Text(table.to_string())],
            )
            .await
            .expect("query master");
        rows.next().await.expect("next").is_some()
    }

    /// One profile's `argv` by `name` (v11 shape), or `None`.
    async fn read_argv(conn: &Connection, name: &str) -> Option<String> {
        let mut rows = conn
            .query(
                "SELECT argv FROM harness_profiles WHERE name = ?1",
                [Value::Text(name.to_string())],
            )
            .await
            .expect("query argv");
        rows.next()
            .await
            .expect("next")
            .map(|r| r.get::<String>(0).expect("argv"))
    }

    const V11_COLUMNS: &str = "name,argv,cwd,config_dir,mcp_seed,output_mode,timeout_ms,\
                               api_auth_mode,api_key_env_var,api_base_url,updated_at";
    const V10_COLUMNS: &str = "prefix,cmd,headless_cmd,args,cwd,config_dir,mcp_seed,output_mode,\
                               timeout_ms,api_auth_mode,api_key_env_var,api_base_url,updated_at";

    /// D2β-1 acceptance 1 + 2: a real v10 FILE reaches `user_version = 11` with
    /// `name`(PK) + `argv` present and every split column GONE, and `argv` is
    /// byte-exact `[cmd] ++ args` (DL-178, probe LEG A).
    #[tokio::test]
    async fn v10_file_migrates_to_v11_argv_is_cmd_then_args() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "claude", "claude", "claude", r#"["-p"]"#).await;
        seed_v10_profile(&conn, "codex", "codex", "codex", r#"["exec","--json"]"#).await;

        migrate(&conn).await.expect("migrate 10 -> 11");

        assert_eq!(user_version(&conn).await.expect("uv"), 11);
        assert_eq!(profile_column_list(&conn).await, V11_COLUMNS);
        assert!(
            profile_columns(&conn)
                .await
                .iter()
                .any(|(name, pk)| name == "name" && *pk == 1),
            "name is the PK"
        );
        assert_eq!(
            read_argv(&conn, "claude").await.as_deref(),
            Some(r#"["claude","-p"]"#)
        );
        assert_eq!(
            read_argv(&conn, "codex").await.as_deref(),
            Some(r#"["codex","exec","--json"]"#)
        );
    }

    /// D2β-1 acceptance 3 (probe LEG B): a row whose `headless_cmd` differs from
    /// `cmd` cannot collapse into ONE argv, so the migration REFUSES, naming
    /// that row and no other — `user_version` stays 10, the v10 shape and every
    /// value are byte-identical, and NO staging table is left behind.
    #[tokio::test]
    async fn v11_refuses_divergent_headless_cmd_and_mutates_nothing() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "claude", "claude", "claude", r#"["-p"]"#).await;
        seed_v10_profile(&conn, "omp", "omp", "omp-headless", r#"["-p"]"#).await;

        let msg = migrate(&conn).await.expect_err("must refuse").to_string();

        assert!(msg.contains("omp"), "offending row unnamed: {msg}");
        assert!(!msg.contains("claude"), "conforming row named: {msg}");
        assert_eq!(user_version(&conn).await.expect("uv"), 10, "no stamp");
        assert_eq!(profile_column_list(&conn).await, V10_COLUMNS);
        assert!(
            !table_present(&conn, "harness_profiles_v11").await,
            "orphan staging table left behind"
        );
        // v10 columns, read inline: `read_profile_row` projects the v11 shape,
        // which by construction does not exist after a refusal.
        let mut rows = conn
            .query(
                "SELECT cmd, headless_cmd, args FROM harness_profiles WHERE prefix = 'omp'",
                (),
            )
            .await
            .expect("query omp");
        let row = rows.next().await.expect("next").expect("omp row survives");
        let got: (String, String, String) = (
            row.get(0).expect("cmd"),
            row.get(1).expect("headless_cmd"),
            row.get(2).expect("args"),
        );
        assert_eq!(
            (got.0.as_str(), got.1.as_str(), got.2.as_str()),
            ("omp", "omp-headless", r#"["-p"]"#),
            "rows must be byte-identical after a refusal"
        );
    }

    /// D2β-1 acceptance 4 — THE F3 LOCK (DL-179, probe LEG E). Hand-built crash
    /// state: staging table populated with the FINAL argv, `harness_profiles`
    /// DROPPED, RENAME never issued, `user_version` still 10. A v10-style
    /// `column_exists("prefix")` guard reports "already v11" here and loses the
    /// table permanently; the SURVIVOR probe must instead RESUME the rename.
    ///
    /// GOES RED on any guard that probes the vanished column.
    #[tokio::test]
    async fn v11_crash_between_drop_and_rename_recovers_the_table_on_replay() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "claude", "claude", "claude", r#"["-p"]"#).await;

        conn.execute_batch(DDL_V11).await.expect("stage");
        conn.execute_batch(r#"UPDATE harness_profiles_v11 SET argv = '["claude","-p"]'"#)
            .await
            .expect("argv");
        conn.execute_batch("DROP TABLE harness_profiles")
            .await
            .expect("crash point");
        assert!(!table_present(&conn, "harness_profiles").await);

        migrate(&conn).await.expect("replay must recover, not skip");

        assert!(
            table_present(&conn, "harness_profiles").await,
            "F3: harness_profiles PERMANENTLY LOST"
        );
        assert_eq!(user_version(&conn).await.expect("uv"), 11);
        assert_eq!(profile_column_list(&conn).await, V11_COLUMNS);
        assert_eq!(
            read_argv(&conn, "claude").await.as_deref(),
            Some(r#"["claude","-p"]"#)
        );
    }

    /// D2β-1 acceptance 5: a second full `migrate` over an already-v11 file is a
    /// clean no-op — no re-rebuild, no argv rewrite, no staging residue.
    #[tokio::test]
    async fn v11_migration_is_idempotent() {
        let dir = tempfile::tempdir().expect("tempdir");
        let conn = v10_file_conn(&dir).await;
        seed_v10_profile(&conn, "codex", "codex", "codex", r#"["exec","--json"]"#).await;

        migrate(&conn).await.expect("first migrate");
        migrate(&conn).await.expect("second migrate is a no-op");

        assert_eq!(user_version(&conn).await.expect("uv"), 11);
        assert_eq!(profile_column_list(&conn).await, V11_COLUMNS);
        assert!(!table_present(&conn, "harness_profiles_v11").await);
        assert_eq!(
            read_argv(&conn, "codex").await.as_deref(),
            Some(r#"["codex","exec","--json"]"#)
        );
    }

    /// S8 PERMANENT LOCK. `column_exists` on a table that does not exist is
    /// `Ok(false)`, NOT `Err` — probed as `missing_table_rows=0
    /// missing_table_err=none` (`docs/evidence/D2A_V10_MECHANISM.txt` P5:
    /// `PRAGMA table_info(<missing>)` returns an EMPTY result set, no error).
    /// The guarded-ALTER replay model for v5/v6/v8 and the coming v10 step all
    /// rest on this; nothing else locks it.
    #[tokio::test]
    async fn column_exists_missing_table_returns_false() {
        let db = Builder::new_local(":memory:").build().await.expect("build");
        let conn = db.connect().expect("connect");
        assert!(
            !column_exists(&conn, "no_such_table_d2a", "x")
                .await
                .expect("missing table must not error"),
        );
    }
}
