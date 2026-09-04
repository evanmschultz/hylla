//! The `harness_profiles` repo: the harness tuple (SPEC §14.1), fully
//! user-customizable, FE-editable. Ships idempotent provisional defaults
//! for `claude` / `codex` / `omp`.
//!
//! SECURITY (HYLLA.md §12): a profile carries an API-key env-var *NAME*
//! ([`HarnessProfile::api_key_env_var`]), never a value, and there is no
//! dedicated secret-value field. `no_secret_value_field` below checks that two
//! ways: an exhaustive destructure that stops COMPILING if such a field is
//! added, and a runtime denylist over PRAGMA column NAMES. Both settle NAMING;
//! neither constrains what a column may CONTAIN. Env VALUES — the `env` map and
//! any `mcp_seed` env table — are refused by NAME before serialization, naming
//! the offending VARIABLES only.
//!
//! `argv` is persisted VERBATIM and is never content-screened. The line sits
//! there because an env value has a designated other home, the environment at
//! spawn time, so refusing it RELOCATES the value; an argv value has no other
//! home, so refusing it would discard the user's own declaration on a guess
//! about what a secret looks like. `tests/argv_on_disk.rs` locks that boundary.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use camino::Utf8PathBuf;
use hylla_config::EnvVarName;
use libsql::{Row, Value};
use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::retry::execute_with_lock_retry;
use crate::util::{self, Listing};
use crate::{SettingsDb, SettingsError};

/// How a spawned harness parses its own stdout (SPEC §14.1 output_mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputMode {
    /// One JSON document on stdout (e.g. claude `-p` json).
    Json,
    /// JSON-lines stream (e.g. codex `exec --json`, w/ #15451 workaround).
    Jsonl,
    /// Unstructured text.
    Text,
}

impl OutputMode {
    /// On-disk discriminant.
    fn as_str(self) -> &'static str {
        match self {
            OutputMode::Json => "json",
            OutputMode::Jsonl => "jsonl",
            OutputMode::Text => "text",
        }
    }

    /// Parses the stored discriminant, failing loudly on any other value.
    fn parse(raw: &str) -> Result<Self, SettingsError> {
        match raw {
            "json" => Ok(OutputMode::Json),
            "jsonl" => Ok(OutputMode::Jsonl),
            "text" => Ok(OutputMode::Text),
            other => Err(SettingsError::CorruptRow(format!(
                "unknown output_mode: {other:?}"
            ))),
        }
    }
}

/// How a spawned harness authenticates (SPEC §14.1 api.auth_mode).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiAuthMode {
    /// Uses the harness's own subscription/OAuth (claude, codex) — no key.
    Subscription,
    /// Reads a key from the env var named by
    /// [`HarnessProfile::api_key_env_var`] (omp/OpenRouter).
    ApiKey,
}

impl ApiAuthMode {
    /// On-disk discriminant.
    fn as_str(self) -> &'static str {
        match self {
            ApiAuthMode::Subscription => "subscription",
            ApiAuthMode::ApiKey => "api_key",
        }
    }

    /// Parses the stored discriminant, failing loudly on any other value.
    fn parse(raw: &str) -> Result<Self, SettingsError> {
        match raw {
            "subscription" => Ok(ApiAuthMode::Subscription),
            "api_key" => Ok(ApiAuthMode::ApiKey),
            other => Err(SettingsError::CorruptRow(format!(
                "unknown api_auth_mode: {other:?}"
            ))),
        }
    }
}

/// One `harness_profiles` row — the v11 tuple + audit timestamp.
///
/// Shape follows HYLLA.md §1 (*calling an agent is JUST running a CLI
/// command*): ONE declared `argv`, never a `cmd`/`args`/`headless_cmd` split
/// (DL-168). `hylla-harness/src/profile.rs` still carries that 4-way split and
/// has NO `argv` field — the flat `Vec<String> argv` is `SpawnRequest`'s
/// (`spawn.rs`), which `SpawnRequest::from_profile` builds by concatenation.
/// `hylla-runtime::routes` lowers this row onto that split (DL-183).
///
/// Field group `api_*` deliberately holds NO secret value: `api_key_env_var`
/// is the NAME of the env var a run reads its key from; the value stays in the
/// environment/keychain (HYLLA.md §12).
#[derive(Debug, Clone, PartialEq)]
pub struct HarnessProfile {
    /// Primary key: profile name (`claude`, `codex`, `omp`, …).
    pub name: String,
    /// Full declared argument vector, `argv[0]` = program (JSON array on
    /// disk). NEVER shell-split — the list IS the declaration.
    pub argv: Vec<String>,
    /// Environment overrides (JSON object on disk).
    pub env: BTreeMap<String, String>,
    /// Working directory; `None` = per-run tmp dir (SPEC §14.1 isolation).
    pub cwd: Option<Utf8PathBuf>,
    /// Config dir seeded with a clean MCP profile (defeats parent inherit).
    pub config_dir: Utf8PathBuf,
    /// Optional MCP seed config (JSON on disk); `None` = no seed.
    pub mcp_seed: Option<Json>,
    /// stdout parse mode.
    pub output_mode: OutputMode,
    /// Per-run timeout in milliseconds; MUST be `> 0` (DB `CHECK` + typed
    /// guard [`SettingsError::InvalidTimeout`]).
    pub timeout_ms: u64,
    /// Authentication mode.
    pub api_auth_mode: ApiAuthMode,
    /// NAME of the env var holding the API key — NEVER the key value; `None`
    /// for subscription auth.
    pub api_key_env_var: Option<String>,
    /// Override base URL for the API endpoint; `None` = harness default.
    pub api_base_url: Option<String>,
    /// Last-write time (UTC), set by the repo on every upsert.
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Upserts a harness profile, stamping `updated_at = now()`.
    ///
    /// Fails loudly with [`SettingsError::InvalidTimeout`] if `timeout_ms == 0`
    /// before any write (ahead of the DB `CHECK`).
    ///
    /// # Errors
    /// Zero timeout, non-empty `env` ([`SettingsError::EnvValuesNotPersistable`],
    /// see [`reject_env_values`]), a non-name `api_key_env_var`
    /// ([`SettingsError::InvalidApiKeyEnvVar`], see [`reject_non_name_key_var`]),
    /// JSON serialization, timestamp formatting, or driver failures.
    pub async fn harness_upsert(&self, profile: &HarnessProfile) -> Result<(), SettingsError> {
        self.harness_upsert_with_retry_observer(profile, |_| std::future::ready(()))
            .await
    }

    async fn harness_upsert_with_retry_observer<OnRetry, RetryFuture>(
        &self,
        profile: &HarnessProfile,
        on_retry: OnRetry,
    ) -> Result<(), SettingsError>
    where
        OnRetry: FnMut(u32) -> RetryFuture,
        RetryFuture: Future<Output = ()>,
    {
        if profile.timeout_ms == 0 {
            return Err(SettingsError::InvalidTimeout {
                name: profile.name.clone(),
            });
        }
        reject_env_values(profile)?;
        reject_non_name_key_var(profile)?;
        let argv_json = serde_json::to_string(&profile.argv)?;
        let mcp_seed = profile
            .mcp_seed
            .as_ref()
            .map(serde_json::to_string)
            .transpose()?;
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params: Vec<Value> = vec![
            Value::Text(profile.name.clone()),
            Value::Text(argv_json),
            opt_text(profile.cwd.as_ref().map(|p| p.as_str().to_string())),
            Value::Text(profile.config_dir.as_str().to_string()),
            opt_text(mcp_seed),
            Value::Text(profile.output_mode.as_str().to_string()),
            Value::Integer(profile.timeout_ms as i64),
            Value::Text(profile.api_auth_mode.as_str().to_string()),
            opt_text(profile.api_key_env_var.clone()),
            opt_text(profile.api_base_url.clone()),
            Value::Text(now),
        ];

        execute_with_lock_retry(
            || self.conn().execute(PROFILE_UPSERT_SQL, params.clone()),
            on_retry,
        )
        .await?;
        Ok(())
    }

    /// Fetches one profile by name; miss = `Ok(None)`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn harness_get(&self, name: &str) -> Result<Option<HarnessProfile>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {PROFILE_COLUMNS} FROM harness_profiles WHERE name = ?1"),
                [Value::Text(name.to_string())],
            )
            .await?;
        match rows.next().await? {
            Some(row) => Ok(Some(row_to_profile(&row)?)),
            None => Ok(None),
        }
    }

    /// Deletes a profile; returns `true` if a row was removed.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn harness_delete(&self, name: &str) -> Result<bool, SettingsError> {
        let affected = execute_with_lock_retry(
            || {
                self.conn().execute(
                    "DELETE FROM harness_profiles WHERE name = ?1",
                    [Value::Text(name.to_string())],
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Lists profiles ordered by name (drain / reported-truncation per
    /// SPEC §1.1.22).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn harness_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<HarnessProfile>, SettingsError> {
        util::list_drained(
            self.conn(),
            &format!("SELECT {PROFILE_COLUMNS} FROM harness_profiles ORDER BY name"),
            limit,
            row_to_profile,
        )
        .await
    }

    /// Idempotently seeds the provisional default profiles for `claude`,
    /// `codex`, and `omp` (SPEC §14.1). Uses `INSERT … ON CONFLICT(name) DO
    /// NOTHING`, so an existing row — default OR user-modified — is left
    /// untouched: re-seeding never creates duplicates and never clobbers user
    /// edits. Returns the count actually inserted.
    ///
    /// # Errors
    /// Non-empty `env` or a non-name `api_key_env_var` on any default (same
    /// guards as [`SettingsDb::harness_upsert`]), JSON/timestamp/driver
    /// failures.
    pub async fn seed_default_harness_profiles(&self) -> Result<usize, SettingsError> {
        let now = util::now_rfc3339()?;
        let mut inserted = 0usize;
        for profile in default_profiles() {
            reject_env_values(&profile)?;
            reject_non_name_key_var(&profile)?;
            let argv_json = serde_json::to_string(&profile.argv)?;
            let params: Vec<Value> = vec![
                Value::Text(profile.name.clone()),
                Value::Text(argv_json),
                opt_text(profile.cwd.as_ref().map(|p| p.as_str().to_string())),
                Value::Text(profile.config_dir.as_str().to_string()),
                Value::Null, // no default MCP seed
                Value::Text(profile.output_mode.as_str().to_string()),
                Value::Integer(profile.timeout_ms as i64),
                Value::Text(profile.api_auth_mode.as_str().to_string()),
                opt_text(profile.api_key_env_var.clone()),
                opt_text(profile.api_base_url.clone()),
                Value::Text(now.clone()),
            ];
            let affected = execute_with_lock_retry(
                || self.conn().execute(PROFILE_SEED_SQL, params.clone()),
                |_| std::future::ready(()),
            )
            .await?;
            inserted += usize::try_from(affected).unwrap_or(0);
        }
        Ok(inserted)
    }
}

/// The `SELECT` column list — 11 names, positions `0..=10`, EXACTLY the order
/// [`row_to_profile`] indexes. Index contract: a name moved/added/removed here
/// silently misassigns every later field, so `profile_columns_index_contract`
/// locks the order against a real row's `column_name`.
///
/// `env` is ABSENT because the column no longer EXISTS: schema v10 dropped it
/// (HYLLA.md §12). The read side moved first (d3.6, while v9 still carried
/// legacy plaintext values) so migration never had a window where they were
/// readable through this API.
const PROFILE_COLUMNS: &str = "name, argv, cwd, config_dir, mcp_seed, \
     output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at";

/// One atomic statement, so the lock retry replays it whole without partial work.
const PROFILE_UPSERT_SQL: &str = "INSERT INTO harness_profiles (
        name, argv, cwd, config_dir, mcp_seed,
        output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at
     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
     ON CONFLICT(name) DO UPDATE SET
        argv = excluded.argv, cwd = excluded.cwd,
        config_dir = excluded.config_dir, mcp_seed = excluded.mcp_seed,
        output_mode = excluded.output_mode, timeout_ms = excluded.timeout_ms,
        api_auth_mode = excluded.api_auth_mode,
        api_key_env_var = excluded.api_key_env_var,
        api_base_url = excluded.api_base_url, updated_at = excluded.updated_at";

/// Seeding's collision decision is `DO NOTHING`, so a replayed attempt observes
/// the durable row rather than clobbering it.
const PROFILE_SEED_SQL: &str = "INSERT INTO harness_profiles (
        name, argv, cwd, config_dir, mcp_seed,
        output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at
     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)
     ON CONFLICT(name) DO NOTHING";

/// Preflight: refuses a profile carrying env VALUES (HYLLA.md §12 — names
/// persist, values stay in the environment). No plaintext `env` column exists,
/// so without this fail-loud refusal a caller's values would vanish SILENTLY —
/// the write would succeed and the round-trip would just come back empty, which
/// is exactly the silent default-coercion HYLLA.md §3 forbids.
/// Called by EVERY write path so the two cannot drift; a one-path preflight is
/// the defect this shape exists to prevent.
///
/// SCOPE IS EVERY persisted ENV-BEARING field, not the one field a reader
/// remembers: `mcp_seed` is equally a [`PROFILE_COLUMNS`] column, and the
/// adapters render its env tables into a config file on disk. The exhaustive
/// destructure below carries that by CONSTRUCTION — a field added to
/// [`HarnessProfile`] fails to compile here until someone decides whether it can
/// carry a value.
///
/// `argv` is DELIBERATELY outside that scope and is stored exactly as declared.
/// An env value has a designated other home — the environment at spawn time —
/// so refusing it relocates the value and costs the user nothing; an argv value
/// has none, so a content screen there would discard a working declaration on a
/// compiled guess about what a secret looks like. `tests/argv_on_disk.rs` locks
/// that boundary, so a scanner added here reddens a test.
///
/// Names are collected into a `BTreeSet`, so the refusal is key-sorted and
/// de-duplicated across fields. Values are never read, so neither the error nor
/// a log can leak one.
fn reject_env_values(profile: &HarnessProfile) -> Result<(), SettingsError> {
    let HarnessProfile {
        name,
        argv: _,
        env,
        cwd: _,
        config_dir: _,
        mcp_seed,
        output_mode: _,
        timeout_ms: _,
        api_auth_mode: _,
        api_key_env_var: _,
        api_base_url: _,
        updated_at: _,
    } = profile;

    let mut names: BTreeSet<String> = env.keys().cloned().collect();
    if let Some(seed) = mcp_seed {
        collect_declared_env_names(seed, &mut Vec::new(), &mut names);
    }
    if names.is_empty() {
        return Ok(());
    }
    Err(SettingsError::EnvValuesNotPersistable {
        name: name.clone(),
        names: names.into_iter().collect(),
    })
}

/// Walks a persisted JSON blob for env declarations, collecting the offending
/// variable NAMES into `out`.
///
/// Ranges over the WHOLE tree rather than the `mcpServers.<name>.env` shape one
/// adapter happens to read: claude and omp serialize the seed VERBATIM — nested
/// and non-string values included — so an env table anywhere reaches disk, and a
/// future adapter shape needs no edit here.
///
/// An `env` that is not an object exposes no variable names, so the JSON PATH is
/// reported in their place; the value itself is never read.
fn collect_declared_env_names(value: &Json, path: &mut Vec<String>, out: &mut BTreeSet<String>) {
    match value {
        Json::Object(map) => {
            for (key, child) in map {
                path.push(key.clone());
                if key == "env" {
                    match child {
                        Json::Object(env) => out.extend(env.keys().cloned()),
                        Json::Null => {}
                        _ => {
                            out.insert(path.join("."));
                        }
                    }
                }
                collect_declared_env_names(child, path, out);
                path.pop();
            }
        }
        Json::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                path.push(i.to_string());
                collect_declared_env_names(item, path, out);
                path.pop();
            }
        }
        _ => {}
    }
}

/// Preflight: refuses an `api_key_env_var` that is not a canonical variable
/// NAME, through the SAME [`EnvVarName::parse`] the config cascade resolves a
/// declared key through — one definition, so the persistence door and the
/// resolution door cannot decide the same input differently. Called by EVERY
/// write path, ahead of serialization, so a refused declaration writes nothing.
///
/// The profile NAME reaches both the validator's declaration-site label and the
/// refusal, and the caller controls it as freely as the declaration — so it is
/// minted once through [`SettingsError::api_key_refusal_label`] and that one
/// value feeds both, closing the leg where a credential pasted into both fields
/// comes back out.
///
/// RESIDUAL: a SHORT name-shaped secret still passes. Nothing here reads the
/// environment or the credential, so a 20-byte uppercase token is
/// indistinguishable from a variable name; no validator can close that.
fn reject_non_name_key_var(profile: &HarnessProfile) -> Result<(), SettingsError> {
    let Some(declared) = profile.api_key_env_var.clone() else {
        return Ok(());
    };
    let label = SettingsError::api_key_refusal_label(&profile.name, &declared);
    if let Err(source) = EnvVarName::parse(&label, declared) {
        return Err(SettingsError::InvalidApiKeyEnvVar {
            name: label,
            source: Box::new(source),
        });
    }
    Ok(())
}

/// Maps an optional string to a nullable libsql [`Value`].
fn opt_text(v: Option<String>) -> Value {
    match v {
        Some(s) => Value::Text(s),
        None => Value::Null,
    }
}

/// Reconstructs a [`HarnessProfile`] from a [`PROFILE_COLUMNS`]-shaped row.
/// `env` is never selected (see [`PROFILE_COLUMNS`]) — always reconstructed
/// EMPTY, so a legacy v9 row's plaintext values cannot surface.
fn row_to_profile(row: &Row) -> Result<HarnessProfile, SettingsError> {
    let name: String = row.get(0)?;
    let argv_json: String = row.get(1)?;
    let cwd: Option<String> = row.get(2)?;
    let config_dir: String = row.get(3)?;
    let mcp_seed: Option<String> = row.get(4)?;
    let output_mode: String = row.get(5)?;
    let timeout_ms: i64 = row.get(6)?;
    let api_auth_mode: String = row.get(7)?;
    let api_key_env_var: Option<String> = row.get(8)?;
    let api_base_url: Option<String> = row.get(9)?;
    let updated_at: String = row.get(10)?;

    let timeout_ms = u64::try_from(timeout_ms).map_err(|_| {
        SettingsError::CorruptRow(format!("negative stored timeout_ms: {timeout_ms}"))
    })?;

    // DL-169: a TYPED decode (`from_str::<Vec<String>>`) embeds the offending
    // stored VALUE in its serde message, so stored content would render into an
    // error/log. Decode untyped, then filter — the diagnostic names the profile
    // and the shape only, never an element.
    let Ok(Json::Array(items)) = serde_json::from_str::<Json>(&argv_json) else {
        return Err(SettingsError::CorruptRow(format!(
            "harness_profiles.argv is not a JSON array for profile {name:?}"
        )));
    };
    let mut argv = Vec::with_capacity(items.len());
    for item in items {
        let Json::String(s) = item else {
            return Err(SettingsError::CorruptRow(format!(
                "harness_profiles.argv holds a non-string element for profile {name:?}"
            )));
        };
        argv.push(s);
    }

    Ok(HarnessProfile {
        name,
        argv,
        env: BTreeMap::new(),
        cwd: cwd.map(Utf8PathBuf::from),
        config_dir: Utf8PathBuf::from(config_dir),
        mcp_seed: mcp_seed
            .map(|s| serde_json::from_str::<Json>(&s))
            .transpose()?,
        output_mode: OutputMode::parse(&output_mode)?,
        timeout_ms,
        api_auth_mode: ApiAuthMode::parse(&api_auth_mode)?,
        api_key_env_var,
        api_base_url,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

/// The three provisional default profiles (SPEC §14.1). Values are PROVISIONAL
/// — flags/model choices firm up as the harness runner lands; `updated_at` is
/// overwritten at seed time.
fn default_profiles() -> Vec<HarnessProfile> {
    let epoch = OffsetDateTime::UNIX_EPOCH;
    vec![
        // claude: subscription/OAuth auth (the DEFAULT — dev ruling 2026-08-07),
        // isolated via config_dir + clean MCP seed.
        // NO `--bare`, deliberate: `claude --help` states that under `--bare`
        // "Anthropic auth is strictly ANTHROPIC_API_KEY or apiKeyHelper via
        // --settings (OAuth and keychain are never read)" — seeding it alongside
        // ApiAuthMode::Subscription + api_key_env_var: None yields a row that can
        // authenticate by NEITHER path, and this seed PERSISTS into settings.db.
        // Hylla is a harness of harnesses: for CONSUMER / USER-DEFINED profiles
        // like this seed it never dictates auth mode/flags — a user wanting
        // `--bare` (hence API-key auth) edits this user-customizable tuple
        // themselves. Distinct from the agents Hylla LAUNCHES ITSELF, which it
        // deliberately DOES constrain (RunDir cwd, pinned MCP, tool floor).
        // COST, stated plainly: dropping `--bare` also drops the settings/hooks/
        // skills/plugin/`.mcp.json`/`CLAUDE.md`/`~/.claude` suppression it gave.
        // Replacing that suppression = follow-up unit, needs a real-binary canary.
        // NOT `--setting-sources`: its empty-string form is undocumented.
        HarnessProfile {
            name: "claude".into(),
            argv: vec!["claude".into(), "-p".into()],
            env: BTreeMap::new(),
            cwd: None,
            config_dir: Utf8PathBuf::from("claude"),
            mcp_seed: None,
            output_mode: OutputMode::Json,
            timeout_ms: 120_000,
            api_auth_mode: ApiAuthMode::Subscription,
            api_key_env_var: None,
            api_base_url: None,
            updated_at: epoch,
        },
        // codex: subscription auth, CODEX_HOME isolation; JSONL output
        // (#15451 workaround handled by the runner's parser).
        HarnessProfile {
            name: "codex".into(),
            argv: vec!["codex".into(), "exec".into(), "--json".into()],
            env: BTreeMap::new(),
            cwd: None,
            config_dir: Utf8PathBuf::from("codex"),
            mcp_seed: None,
            output_mode: OutputMode::Jsonl,
            timeout_ms: 120_000,
            api_auth_mode: ApiAuthMode::Subscription,
            api_key_env_var: None,
            api_base_url: None,
            updated_at: epoch,
        },
        // omp: OpenRouter (good OSS model); API-key auth reads the key from the
        // NAMED env var at spawn time; the profile persists that NAME only.
        HarnessProfile {
            name: "omp".into(),
            argv: vec!["omp".into(), "-p".into()],
            env: BTreeMap::new(),
            cwd: None,
            config_dir: Utf8PathBuf::from("omp"),
            mcp_seed: None,
            output_mode: OutputMode::Text,
            timeout_ms: 120_000,
            api_auth_mode: ApiAuthMode::ApiKey,
            api_key_env_var: Some("OPENROUTER_API_KEY".into()),
            api_base_url: Some("https://openrouter.ai/api/v1".into()),
            updated_at: epoch,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn sample(name: &str, timeout_ms: u64) -> HarnessProfile {
        let mut env = BTreeMap::new();
        env.insert("FOO".into(), "bar".into());
        env.insert("BAZ".into(), "qux".into());
        HarnessProfile {
            name: name.into(),
            // `b c` stays ONE element: argv is declared, never shell-split.
            argv: vec!["x".into(), "a".into(), "b c".into(), "--flag=1".into()],
            env,
            cwd: None,
            config_dir: Utf8PathBuf::from("cfg"),
            mcp_seed: Some(json!({ "mcpServers": {} })),
            output_mode: OutputMode::Jsonl,
            timeout_ms,
            api_auth_mode: ApiAuthMode::ApiKey,
            api_key_env_var: Some("MY_KEY_NAME".into()),
            api_base_url: Some("https://example.test/v1".into()),
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
    }

    /// ASSERTION INVERTED (D2-α d3.3). This test previously round-tripped
    /// `sample()`'s populated env and asserted `got.env == p.env`; that assertion
    /// WAS the leak — it locked in persisting env VALUES to a plaintext column
    /// (HYLLA.md §12). Kept rather than deleted so the old behaviour cannot
    /// silently return: it now asserts the write is REFUSED, names-only, with no
    /// value in the rendered error.
    #[tokio::test]
    async fn upsert_rejects_env_values() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut p = sample("claude", 90_000);
        p.env.clear();
        p.env.insert("MY_SECRET".into(), "s3cr3t-value".into());

        let err = db.harness_upsert(&p).await.expect_err("must reject");
        let SettingsError::EnvValuesNotPersistable { name, names } = &err else {
            panic!("wrong variant");
        };
        assert_eq!(name, "claude");
        assert!(names.contains(&"MY_SECRET".to_string()));
        assert!(
            !err.to_string().contains("s3cr3t-value"),
            "rendered error must not carry an env VALUE"
        );
        // Fail-loud, zero-mutation: nothing was written.
        assert!(db.harness_get("claude").await.expect("get").is_none());
    }

    /// Acceptance (d): an EMPTY env still round-trips through path 1, preserving
    /// the argv array (order + embedded spaces) and every other field.
    #[tokio::test]
    async fn profile_roundtrip_preserves_argv_with_empty_env() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut p = sample("claude", 90_000);
        p.env.clear();
        db.harness_upsert(&p).await.expect("upsert");
        let got = db.harness_get("claude").await.expect("get").expect("some");

        assert_eq!(got.argv, p.argv);
        assert!(got.env.is_empty());
        assert_eq!(got.cwd, p.cwd);
        assert_eq!(got.config_dir, p.config_dir);
        assert_eq!(got.mcp_seed, p.mcp_seed);
        assert_eq!(got.output_mode, p.output_mode);
        assert_eq!(got.timeout_ms, p.timeout_ms);
        assert_eq!(got.api_auth_mode, p.api_auth_mode);
        assert_eq!(got.api_key_env_var, p.api_key_env_var);
        assert_eq!(got.api_base_url, p.api_base_url);
    }

    /// RENAMED + PREMISE REWRITTEN (D2-α d3.11). Was
    /// `read_path_ignores_legacy_env_column`: it raw-INSERTed plaintext env
    /// VALUES to prove the v9-era projection skipped them. At v10 the column is
    /// DROPPED, so that INSERT is a hard SQL error and the premise is dead — the
    /// leak is designed out, not filtered out. What still needs locking: `env`
    /// cannot come back through the schema, and `row_to_profile` maps every
    /// remaining position correctly with `env` synthesized EMPTY.
    #[tokio::test]
    async fn read_path_yields_empty_env_after_v10_drop() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut cols = db
            .conn()
            .query("PRAGMA table_info(harness_profiles)", ())
            .await
            .expect("pragma");
        while let Some(row) = cols.next().await.expect("next") {
            assert_ne!(
                row.get::<String>(1).expect("col name"),
                "env",
                "v10 dropped the plaintext env column; it must not return"
            );
        }

        db.conn()
            .execute(
                "INSERT INTO harness_profiles (
                    name, argv, cwd, config_dir, mcp_seed,
                    output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at
                 ) VALUES ('legacy', '[\"x\",\"a\"]', NULL, 'cfg', NULL,
                    'jsonl', 1000, 'api_key', 'MY_KEY_NAME', NULL, '1970-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("raw insert");

        let got = db.harness_get("legacy").await.expect("get").expect("some");
        assert!(got.env.is_empty(), "env is synthesized empty, never stored");
        // Every OTHER field still lands correctly (index shift is not silent).
        assert_eq!(got.argv, vec!["x".to_string(), "a".to_string()]);
        assert_eq!(got.config_dir, Utf8PathBuf::from("cfg"));
        assert_eq!(got.timeout_ms, 1000);
        assert_eq!(got.api_key_env_var.as_deref(), Some("MY_KEY_NAME"));
    }

    /// Acceptance (d), INDEX-DRIFT LOCK: asserts the live `SELECT`'s column
    /// NAMES at positions 0..=10 via `Row::column_name` (libsql 0.9.30). A
    /// round-trip cannot catch an off-by-one between type-compatible columns
    /// (e.g. `cwd`/`config_dir`), so the contract is pinned by name.
    #[tokio::test]
    async fn profile_columns_index_contract() {
        assert_eq!(PROFILE_COLUMNS.split(',').count(), 11);
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_harness_profiles().await.expect("seed");
        let mut rows = db
            .conn()
            .query(
                &format!("SELECT {PROFILE_COLUMNS} FROM harness_profiles LIMIT 1"),
                (),
            )
            .await
            .expect("query");
        let row = rows.next().await.expect("next").expect("seeded row");
        let expected = [
            "name",
            "argv",
            "cwd",
            "config_dir",
            "mcp_seed",
            "output_mode",
            "timeout_ms",
            "api_auth_mode",
            "api_key_env_var",
            "api_base_url",
            "updated_at",
        ];
        assert_eq!(row.column_count(), 11);
        for (i, name) in expected.iter().enumerate() {
            assert_eq!(row.column_name(i as i32), Some(*name), "column {i} drifted");
        }
    }

    /// A pasted credential long enough to be a secret is refused, and the ROW
    /// IS ABSENT afterwards: an error return alone would still admit a partial
    /// upsert. Real on-disk db, read back through libsql's own engine.
    #[tokio::test]
    async fn upsert_refuses_a_pasted_secret_and_writes_no_row() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open");
        let pasted =
            "SK7QP2ZM9X4TVB8CNH3GLW6RYD1EJF5AU0KOI2PS9TXQ4MZV7BND8CGH3RLW6YEJ1F5A".to_owned();
        assert_eq!(pasted.len(), 68, "must exceed EnvVarName::MAX_LEN");
        let mut p = sample("omp", 90_000);
        p.env.clear();
        p.api_key_env_var = Some(pasted.clone());

        let err = db.harness_upsert(&p).await.expect_err("must reject");
        assert!(matches!(
            err,
            SettingsError::InvalidApiKeyEnvVar { ref name, .. } if name == "omp"
        ));
        assert!(
            !format!("{err}{err:?}").contains(&pasted),
            "the refusal must never carry the rejected string"
        );

        let mut rows = db
            .conn()
            .query("SELECT count(name) FROM harness_profiles", ())
            .await
            .expect("count");
        let row = rows.next().await.expect("next").expect("one row");
        assert_eq!(row.get::<i64>(0).expect("count"), 0, "no row may exist");
    }

    /// A refusal must not hand back the credential it refused. The profile NAME
    /// is declared by the same caller as `api_key_env_var`, so a single paste
    /// reaches both, and every rendering an operator or logger can walk —
    /// `Display`, `Debug`, their alternates, and the whole `source()` chain —
    /// must stay clean. The fixture is credential-SHAPED and inside every
    /// length rule: a benign name cannot detect this leg at all.
    #[tokio::test]
    async fn upsert_refuses_a_credential_named_profile_without_echoing_it() {
        use std::error::Error as _;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open");
        let pasted = "sk-proj-9x4tvb8cnh3glw6ryd1ejf5au0koi2ps".to_owned();
        assert!(
            pasted.len() <= EnvVarName::MAX_LEN,
            "fixture must be refused on character class, not length"
        );
        let mut p = sample(&pasted, 90_000);
        p.env.clear();
        p.api_key_env_var = Some(pasted.clone());

        let err = db.harness_upsert(&p).await.expect_err("must reject");
        let chain = err.source().expect("source chain must survive boxing");
        let renderings =
            format!("{err}|{err:#}|{err:?}|{err:#?}|{chain}|{chain:#}|{chain:?}|{chain:#?}");
        assert!(
            !renderings.contains(&pasted),
            "the refusal reproduced the rejected string: {renderings}"
        );
    }

    /// The persistence door and the resolution door decide the SAME input the
    /// SAME way. Asserted as an outcome: a second copy of the rule with any
    /// different bound or character class fails this table.
    #[tokio::test]
    async fn both_doors_agree_on_every_declared_name() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open");
        let at_limit = "A".repeat(EnvVarName::MAX_LEN);
        let over_limit = "A".repeat(EnvVarName::MAX_LEN + 1);
        let cases = [
            "OPENROUTER_API_KEY",
            "_LEADING_UNDERSCORE",
            "",
            "lowercase_name",
            "HAS-DASH",
            "HAS SPACE",
            "9LEADING_DIGIT",
            "HYLLA_RESERVED",
            at_limit.as_str(),
            over_limit.as_str(),
        ];

        for (i, case) in cases.iter().enumerate() {
            let resolution_accepts = EnvVarName::parse("probe", (*case).to_owned()).is_ok();
            let mut p = sample(&format!("p{i}"), 90_000);
            p.env.clear();
            p.api_key_env_var = Some((*case).to_owned());
            let persistence_accepts = db.harness_upsert(&p).await.is_ok();
            assert_eq!(
                persistence_accepts, resolution_accepts,
                "doors disagree on case {i}"
            );
        }
    }

    /// Proven causally, not by hoping two writes overlap: an independent
    /// file-backed handle holds SQLite's write lock until the contender reports
    /// that its first real execute returned `SQLITE_BUSY`. Only then is the
    /// holder released; the contender's fresh execute must land a durable row.
    /// Without the retry the contender returns `database is locked`, which
    /// reaches an HTTP caller as a 500.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn harness_upsert_retries_a_real_second_connection_lock() {
        use std::sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        };
        use tokio::sync::Barrier;

        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let holder = SettingsDb::open(&path).await.expect("open holder");
        let contender = SettingsDb::open(&path).await.expect("open contender");
        holder
            .conn()
            .execute_batch("BEGIN IMMEDIATE")
            .await
            .expect("hold independent file write lock");
        holder
            .conn()
            .execute("DELETE FROM harness_profiles WHERE name = 'nobody'", ())
            .await
            .expect("take the reserved lock");

        let retry_observed = Arc::new(Barrier::new(2));
        let retry_released = Arc::new(Barrier::new(2));
        let retry_count = Arc::new(AtomicUsize::new(0));
        let task_observed = Arc::clone(&retry_observed);
        let task_released = Arc::clone(&retry_released);
        let task_retry_count = Arc::clone(&retry_count);

        let contender_task = tokio::spawn(async move {
            let mut p = sample("contended", 90_000);
            p.env.clear();
            contender
                .harness_upsert_with_retry_observer(&p, move |_| {
                    let observed = Arc::clone(&task_observed);
                    let released = Arc::clone(&task_released);
                    let retry_count = Arc::clone(&task_retry_count);
                    async move {
                        assert_eq!(
                            retry_count.fetch_add(1, Ordering::SeqCst),
                            0,
                            "the released lock must let the first fresh execute finish"
                        );
                        observed.wait().await;
                        released.wait().await;
                    }
                })
                .await
        });

        // Bounded: a path that never retries would otherwise leave this barrier
        // unmet forever, turning the refutation into a hang instead of a failure.
        tokio::time::timeout(std::time::Duration::from_secs(5), retry_observed.wait())
            .await
            .expect("the contended upsert must retry, not fail on the lock");
        holder
            .conn()
            .execute_batch("COMMIT")
            .await
            .expect("release the independent file write lock");
        retry_released.wait().await;

        contender_task
            .await
            .expect("join contender")
            .expect("the contended upsert must succeed once the holder commits");
        assert_eq!(retry_count.load(Ordering::SeqCst), 1);

        let stored = holder
            .harness_get("contended")
            .await
            .expect("read back")
            .expect("durable row");
        assert_eq!(stored.timeout_ms, 90_000);
    }

    /// Zero timeout is rejected before any write (typed, fail-loud).
    #[tokio::test]
    async fn zero_timeout_rejected() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let err = db
            .harness_upsert(&sample("z", 0))
            .await
            .expect_err("must reject");
        assert!(matches!(err, SettingsError::InvalidTimeout { .. }));
        assert!(db.harness_get("z").await.expect("get").is_none());
    }

    /// Acceptance (b): seeding creates exactly 3 profiles; re-seed inserts 0
    /// (no dupes) and does not clobber a user-modified row.
    #[tokio::test]
    async fn seed_is_idempotent_and_non_clobbering() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let n = db.seed_default_harness_profiles().await.expect("seed");
        assert_eq!(n, 3);
        assert_eq!(db.harness_list(None).await.expect("list").items.len(), 3);

        // User modifies the claude profile.
        let mut edited = db.harness_get("claude").await.expect("get").expect("some");
        edited.timeout_ms = 5_000;
        edited.argv = vec!["claude".into(), "--custom".into()];
        db.harness_upsert(&edited).await.expect("edit");

        // Re-seed: 0 inserted, count unchanged, user edit intact.
        let n2 = db.seed_default_harness_profiles().await.expect("re-seed");
        assert_eq!(n2, 0);
        assert_eq!(db.harness_list(None).await.expect("list").items.len(), 3);
        let after = db.harness_get("claude").await.expect("get").expect("some");
        assert_eq!(after.timeout_ms, 5_000);
        assert_eq!(
            after.argv,
            vec!["claude".to_string(), "--custom".to_string()]
        );
    }

    /// Path 2 (`seed_default_harness_profiles`) guards with the SAME preflight.
    /// It has no argument, and `default_profiles()` is a fixed private vec, so a
    /// populated env cannot be injected through the public seed API — this drives
    /// the exact fn the seed loop calls, on the exact profile shape, and the
    /// companion test below proves the loop's inputs are all guard-clean.
    #[test]
    fn seed_guard_rejects_env_values() {
        let mut p = sample("omp", 1_000);
        p.env.clear();
        p.env.insert("MY_SECRET".into(), "s3cr3t-value".into());

        let err = reject_env_values(&p).expect_err("must reject");
        let SettingsError::EnvValuesNotPersistable { name, names } = &err else {
            panic!("wrong variant");
        };
        assert_eq!(name, "omp");
        assert!(names.contains(&"MY_SECRET".to_string()));
        assert!(
            !err.to_string().contains("s3cr3t-value"),
            "rendered error must not carry an env VALUE"
        );
    }

    /// The seed's env table is a PERSISTED env-bearing field and takes the same
    /// refusal as `profile.env`: `mcp_seed` sits in [`PROFILE_COLUMNS`], is
    /// serialized on both write paths, and is read back by [`row_to_profile`],
    /// so a value declared there reaches `settings.db` — and, through the
    /// adapters that render the seed, a generated config file on disk.
    #[tokio::test]
    async fn upsert_rejects_env_values_declared_in_the_mcp_seed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut p = sample("codex", 90_000);
        p.env.clear();
        p.mcp_seed = Some(json!({
            "mcpServers": {
                "hylla": {
                    "command": "lagom",
                    "env": { "SEED_SECRET": "sk-NOT-A-REAL-KEY-0001" }
                }
            }
        }));

        let err = db.harness_upsert(&p).await.expect_err("must reject");
        let SettingsError::EnvValuesNotPersistable { name, names } = &err else {
            panic!("wrong variant: {err:?}");
        };
        assert_eq!(name, "codex");
        assert_eq!(names, &["SEED_SECRET".to_string()]);
        assert!(
            !err.to_string().contains("sk-NOT-A-REAL-KEY-0001"),
            "rendered error must not carry an env VALUE"
        );
        // Fail-loud, zero-mutation: nothing was written.
        assert!(db.harness_get("codex").await.expect("get").is_none());
    }

    /// RANGING, not enumeration: the guard walks the WHOLE seed instead of the
    /// single `mcpServers.<name>.env` path codex happens to read — claude and
    /// omp serialize the seed VERBATIM, so an `env` table at any depth under any
    /// key reaches disk. An empty table declares no value and stays accepted.
    #[test]
    fn seed_guard_ranges_over_env_tables_at_any_depth() {
        let mut p = sample("omp", 1_000);
        p.env.clear();
        p.mcp_seed = Some(json!({
            "servers": [{ "nested": { "env": { "DEEP_SECRET": "sk-NOT-A-REAL-KEY-0002" } } }]
        }));

        let err = reject_env_values(&p).expect_err("must reject");
        let SettingsError::EnvValuesNotPersistable { names, .. } = &err else {
            panic!("wrong variant: {err:?}");
        };
        assert_eq!(names, &["DEEP_SECRET".to_string()]);
        assert!(
            !err.to_string().contains("sk-NOT-A-REAL-KEY-0002"),
            "rendered error must not carry an env VALUE"
        );

        p.mcp_seed = Some(json!({ "mcpServers": { "hylla": { "env": {} } } }));
        reject_env_values(&p).expect("an empty env table declares no value");
    }

    /// Acceptance (d), path 2: every shipped default is env-empty, so the seed
    /// still inserts all 3. A future default gaining an env VALUE fails HERE
    /// rather than at a user's first seed.
    #[tokio::test]
    async fn seed_defaults_pass_env_guard_and_still_write() {
        for p in default_profiles() {
            reject_env_values(&p).expect("shipped default must carry no env values");
        }
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(db.seed_default_harness_profiles().await.expect("seed"), 3);
    }

    /// AUTH CONTRADICTION GUARD (dev ruling 2026-08-07). `--bare` makes claude
    /// read ONLY `ANTHROPIC_API_KEY`/apiKeyHelper — OAuth + keychain never read.
    /// A seed declaring [`ApiAuthMode::Subscription`] while passing `--bare`
    /// authenticates by NEITHER path, and a seed PERSISTS into settings.db.
    /// Covers EVERY seeded profile so a future edit cannot reintroduce it.
    #[test]
    fn no_seeded_subscription_profile_passes_bare() {
        let profiles = default_profiles();
        assert!(!profiles.is_empty(), "seed must not be empty");
        for p in &profiles {
            if p.api_auth_mode == ApiAuthMode::Subscription {
                assert!(
                    !p.argv.iter().any(|a| a == "--bare"),
                    "{}: --bare disables OAuth, contradicting Subscription auth",
                    p.name
                );
            }
        }
    }

    /// Acceptance (e), type-level proof: destructuring EVERY field of
    /// [`HarnessProfile`] without `..` — if a future edit added a secret-value
    /// field (`api_key`, `api_secret`, …) this test would fail to compile,
    /// forcing review. That compile-time half is the proof. The two assertions
    /// are weaker and differently scoped: the first compares the destructured
    /// `api_key_env_var` with the literal `sample` sets, so it confirms the
    /// FIXTURE rather than the field's contract; the second is a runtime
    /// denylist over PRAGMA column NAMES. Neither says anything about what a
    /// column may CONTAIN: `argv` is a TEXT column and carries whatever the
    /// user declared.
    #[tokio::test]
    async fn no_secret_value_field() {
        let HarnessProfile {
            name: _,
            argv: _,
            env: _,
            cwd: _,
            config_dir: _,
            mcp_seed: _,
            output_mode: _,
            timeout_ms: _,
            api_auth_mode: _,
            api_key_env_var,
            api_base_url: _,
            updated_at: _,
        } = sample("k", 1);
        // The only credential-shaped field holds a NAME, not a value.
        assert_eq!(api_key_env_var.as_deref(), Some("MY_KEY_NAME"));

        // Name-level check over the names enumerated below. It settles NAMING,
        // not containment — `argv` holds the declaration verbatim.
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut rows = db
            .conn()
            .query("PRAGMA table_info(harness_profiles)", ())
            .await
            .expect("pragma");
        let mut cols = Vec::new();
        while let Some(row) = rows.next().await.expect("next") {
            cols.push(row.get::<String>(1).expect("col name"));
        }
        assert!(cols.contains(&"api_key_env_var".to_string()));
        // `env` is FIRST-CLASS here (D2-α d3.12, sol S9): it was the ONE column
        // that actually persisted plaintext secret VALUES, yet the list omitted
        // it while the destructure above spells `env: _` — so this test was
        // vacuous on the exact column the v10 migration exists to remove.
        for forbidden in [
            "env",
            "api_key",
            "api_secret",
            "api_key_value",
            "api_token",
            "secret",
        ] {
            assert!(
                !cols.iter().any(|c| c == forbidden),
                "secret-value column {forbidden:?} must not exist"
            );
        }
    }
}
