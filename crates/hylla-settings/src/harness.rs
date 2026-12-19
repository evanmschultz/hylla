//! The `harness_profiles` repo: the declared harness tuple, fully
//! user-customizable, FE-editable. Ships defaults for `claude` / `codex` /
//! `omp`, declared in `seed/harness_profiles.json`.
//!
//! SECURITY: a profile carries an API-key env-var *NAME*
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
//! about what a secret looks like. `tests/it/argv_on_disk.rs` locks that boundary.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;

use camino::Utf8PathBuf;
use hylla_config::EnvVarName;
use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::db::{Query, Row, Transaction, Value};
use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::retry::{count_returned_with_lock_retry, execute_with_lock_retry};
use crate::seed::{
    Conffile, ShippedDifference, ShippedSeedReport, canonical_hash, conffile_verdict,
    record_shipped, seed_read_first, shipped_row_id, unreadable,
};
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// How a spawned harness parses its own stdout — a declared per-profile
/// column, not sniffed from the harness at spawn time. The framing vocabulary
/// itself is compiled: `parse` admits the three discriminants below and
/// rejects an unrecognised stored value as a corrupt row. The parser-side
/// vocabulary is a separate compiled enum, `hylla_harness::OutputMode`, which
/// `hylla_runtime::routes` lowers this one onto.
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
    pub fn as_str(self) -> &'static str {
        match self {
            OutputMode::Json => "json",
            OutputMode::Jsonl => "jsonl",
            OutputMode::Text => "text",
        }
    }

    /// Reads a CALLER-declared discriminant. `None` is an undeclared spelling,
    /// which a surface owes an invalid-input refusal — distinct from
    /// [`OutputMode::parse`], whose `None` means a row nobody could have written
    /// through this crate.
    pub fn declared(raw: &str) -> Option<Self> {
        match raw {
            "json" => Some(OutputMode::Json),
            "jsonl" => Some(OutputMode::Jsonl),
            "text" => Some(OutputMode::Text),
            _ => None,
        }
    }

    /// Parses the stored discriminant, failing loudly on any other value.
    fn parse(raw: &str) -> Result<Self, SettingsError> {
        Self::declared(raw)
            .ok_or_else(|| SettingsError::CorruptRow(format!("unknown output_mode: {raw:?}")))
    }
}

/// How a spawned harness authenticates. A key's VALUE is never in this row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApiAuthMode {
    /// Uses the harness's own subscription/OAuth (claude, codex) — no key.
    Subscription,
    /// Reads a key from the env var named by
    /// [`HarnessProfile::api_key_env_var`] (omp/OpenRouter).
    ApiKey,
    /// No credential at all — a local endpoint (Ollama and kin) the user
    /// declared as needing none.
    None,
}

impl ApiAuthMode {
    /// On-disk discriminant.
    pub fn as_str(self) -> &'static str {
        match self {
            ApiAuthMode::Subscription => "subscription",
            ApiAuthMode::ApiKey => "api_key",
            ApiAuthMode::None => "none",
        }
    }

    /// Reads a CALLER-declared discriminant, on the
    /// [`OutputMode::declared`] contract.
    pub fn declared(raw: &str) -> Option<Self> {
        match raw {
            "subscription" => Some(ApiAuthMode::Subscription),
            "api_key" => Some(ApiAuthMode::ApiKey),
            "none" => Some(ApiAuthMode::None),
            _ => None,
        }
    }

    /// Parses the stored discriminant, failing loudly on any other value.
    fn parse(raw: &str) -> Result<Self, SettingsError> {
        Self::declared(raw)
            .ok_or_else(|| SettingsError::CorruptRow(format!("unknown api_auth_mode: {raw:?}")))
    }
}

/// One `harness_profiles` row — the v11 tuple + audit timestamp.
///
/// Shape follows the hardcode-nothing rule (*calling an agent is JUST running a CLI
/// command*): ONE declared `argv`, never a `cmd`/`args`/`headless_cmd` split.
/// `hylla-harness/src/profile.rs` carries that 4-way split and has NO `argv`
/// field — the flat `Vec<String> argv` is `SpawnRequest`'s (`spawn.rs`), which
/// `SpawnRequest::from_profile` builds by concatenation.
/// `hylla-runtime::routes` lowers this row onto that split.
///
/// Field group `api_*` deliberately holds NO secret value: `api_key_env_var`
/// is the NAME of the env var a run reads its key from; the value stays in the
/// environment/keychain.
#[derive(Debug, Clone, PartialEq)]
pub struct HarnessProfile {
    /// Primary key: profile name (`claude`, `codex`, `omp`, …).
    pub name: String,
    /// Full declared argument vector, `argv[0]` = program (JSON array on
    /// disk). NEVER shell-split — the list IS the declaration.
    pub argv: Vec<String>,
    /// Environment VALUES: always empty on a stored row, and refused on write
    /// ([`reject_env_values`]). A value lives in the environment, never here.
    pub env: BTreeMap<String, String>,
    /// NAMES of the variables the spawn passes from the spawning environment to
    /// the harness, read at spawn time. The spawn clears everything else, so a
    /// harness found through `PATH` or logged in under `HOME` declares both. A
    /// name the spawning environment does not hold refuses the spawn, naming it.
    pub env_names: Vec<String>,
    /// Working directory; `None` = per-run tmp dir, so runs stay isolated.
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
        reject_non_name_env_names(profile)?;
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = profile_params(profile, &now)?;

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
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(Some(row_to_profile(&row)?)),
            None => Ok(None),
        }
    }

    /// Deletes a profile; returns `true` if a row was removed.
    ///
    /// A profile an `agent_routes` row still names is refused with
    /// [`SettingsError::ProfileInUse`] naming the referencing keys, so the caller
    /// can retire those declarations rather than read a bare foreign-key
    /// `Backend` failure it cannot branch on.
    ///
    /// The guard rides INSIDE the `DELETE` ([`PROFILE_DELETE_SQL`]) rather than
    /// running as a preceding `SELECT`: an unguarded check-then-delete would let
    /// a rival writer add a route in the window and strand it. One statement is
    /// atomic, so THIS call cannot remove a referent a live reference names;
    /// what holds that against every writer on a connection `hylla-settings`
    /// opened is the foreign key `migrate::enable_foreign_keys` arms — the
    /// pragma is per-connection, so a connection opened anywhere else is outside
    /// its reach.
    ///
    /// The DELETE and the classifying read are still two statements, so a rival
    /// can retire the last route between them and leave a present, unreferenced,
    /// undeleted profile. [`classify_delete`] names that state `Raced` instead of
    /// reporting it as absent, and [`delete_with_race_retry`] re-runs the whole
    /// attempt: the next DELETE either removes the row or observes whatever the
    /// rival left. What the loop guarantees is that a returned `Ok(false)` was
    /// decided by a classification that SAW no profile row — never inferred from
    /// an empty route set — and that a state which keeps racing surfaces as
    /// [`SettingsError::DeleteRaceExhausted`] rather than as absence.
    ///
    /// # Errors
    /// [`SettingsError::ProfileInUse`] when a route still names the profile;
    /// [`SettingsError::DeleteRaceExhausted`] when every attempt raced; driver
    /// failures.
    pub async fn harness_delete(&self, name: &str) -> Result<bool, SettingsError> {
        self.harness_delete_with_retry_observer(name, |_| std::future::ready(()))
            .await
    }

    /// `Clone` because [`delete_with_race_retry`] re-runs the whole attempt: the
    /// observer outlives any one of them, so each attempt gets its own handle
    /// while the state the caller watches stays behind it.
    async fn harness_delete_with_retry_observer<OnRetry, RetryFuture>(
        &self,
        name: &str,
        on_retry: OnRetry,
    ) -> Result<bool, SettingsError>
    where
        OnRetry: FnMut(u32) -> RetryFuture + Clone,
        RetryFuture: Future<Output = ()>,
    {
        delete_with_race_retry(name, || self.harness_delete_attempt(name, on_retry.clone())).await
    }

    /// ONE delete, plus a classifying read only when nothing was deleted.
    ///
    /// The read is a single statement ([`PROFILE_DELETE_CLASSIFY_SQL`]) covering
    /// both the profile row and the referencing keys, so the presence half and
    /// the route half are decided against one snapshot.
    ///
    /// What [`delete_with_race_retry`] absorbs is the DELETE-to-`SELECT`
    /// window, open to writers on ANY connection and to this handle's other
    /// callers, whose statements take their turns between these two.
    async fn harness_delete_attempt<OnRetry, RetryFuture>(
        &self,
        name: &str,
        on_retry: OnRetry,
    ) -> Result<DeleteOutcome, SettingsError>
    where
        OnRetry: FnMut(u32) -> RetryFuture,
        RetryFuture: Future<Output = ()>,
    {
        let affected = count_returned_with_lock_retry(
            || {
                self.conn()
                    .query(PROFILE_DELETE_SQL, [Value::Text(name.to_string())])
            },
            on_retry,
        )
        .await?;
        // A removed row needs no classification: PROFILE_DELETE_SQL's NOT
        // EXISTS arm already decided presence and references atomically.
        if affected > 0 {
            return Ok(DeleteOutcome::Removed);
        }
        let rows = self
            .conn()
            .query(PROFILE_DELETE_CLASSIFY_SQL, [Value::Text(name.to_string())])
            .await
            .seal()?;
        let mut present = false;
        let mut agent_types = Vec::new();
        for row in rows {
            if row.get::<i64>(0).seal()? == 0 {
                present = true;
            } else {
                agent_types.push(row.get(1).seal()?);
            }
        }
        Ok(classify_delete(affected, present, agent_types))
    }

    /// Lists profiles ordered by name, drained, or truncated and reported.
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

    /// Seeds the shipped profiles in [`SEED_HARNESS_PROFILES`] under the dpkg conffile rule, in
    /// ONE transaction, taken only when a profile or record is still to write.
    ///
    /// A name never seeded is inserted. A row still holding what a seed wrote — or what an older
    /// release shipped, listed as `previously_shipped` — was never edited, so a changed shipped
    /// declaration replaces it; without that, an install that predates a fix keeps the broken
    /// default forever. A row the user edited is KEPT and named in
    /// [`ShippedSeedReport::edited_kept`]. A seeded name the user deleted stays deleted.
    ///
    /// # Errors
    /// A malformed shipped seed, non-empty `env` or a non-name `api_key_env_var` on any default
    /// (same guards as [`SettingsDb::harness_upsert`]), JSON/timestamp/driver failures.
    pub async fn seed_default_harness_profiles(&self) -> Result<ShippedSeedReport, SettingsError> {
        let shipped = shipped_profiles()?;
        let now = util::now_rfc3339()?;
        seed_read_first(self.conn(), move |s| {
            let mut report = ShippedSeedReport::default();
            for seed in &shipped {
                let profile = &seed.profile;
                reject_env_values(profile)?;
                reject_non_name_key_var(profile)?;
                reject_non_name_env_names(profile)?;
                let shipped_hash = canonical_hash(&declared_json(profile))?;
                let current = current_profile_hash(s.tx(), &profile.name)?;
                let verdict = conffile_verdict(
                    s,
                    PROFILE_SEED_SET,
                    &profile.name,
                    &shipped_hash,
                    &seed.previously_shipped,
                    current.as_deref(),
                    &now,
                )?;
                if matches!(verdict, Conffile::Insert | Conffile::Replace) {
                    s.write()?
                        .run(PROFILE_UPSERT_SQL, profile_params(profile, &now)?)
                        .seal()?;
                }
                report.note(profile.name.clone(), verdict);
            }
            Ok(report)
        })
        .await
    }

    /// Every shipped profile whose stored row is not this release's declaration. A profile the
    /// user deleted is not listed: deleting it was their choice.
    pub(crate) async fn harness_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let mut out = Vec::new();
        for seed in shipped_profiles()? {
            let name = &seed.profile.name;
            let shipped = declared_json(&seed.profile);
            let yours = match self.harness_get(name).await {
                Ok(Some(stored)) => declared_json(&stored),
                Ok(None) => continue,
                Err(
                    e @ (SettingsError::CorruptRow(_)
                    | SettingsError::Json(_)
                    | SettingsError::StoredApiKeyEnvVarInvalid { .. }),
                ) => unreadable(&e),
                Err(e) => return Err(e),
            };
            if canonical_hash(&yours)? != canonical_hash(&shipped)? {
                out.push(ShippedDifference::new(
                    PROFILE_SEED_SET,
                    name,
                    yours,
                    shipped,
                ));
            }
        }
        Ok(out)
    }

    /// Writes this release's profile `name` over the stored row, bringing back one the user
    /// deleted, and records it as shipped so the next release moves it again.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] when no shipped profile is named `name`; the seed's own
    /// guards, timestamp or driver failures.
    pub async fn harness_reset_to_shipped(&self, name: &str) -> Result<(), SettingsError> {
        let profile = shipped_profiles()?
            .into_iter()
            .map(|s| s.profile)
            .find(|p| p.name == name)
            .ok_or_else(|| SettingsError::NotShipped {
                id: shipped_row_id(PROFILE_SEED_SET, name),
            })?;
        reject_env_values(&profile)?;
        reject_non_name_key_var(&profile)?;
        reject_non_name_env_names(&profile)?;
        let hash = canonical_hash(&declared_json(&profile))?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                tx.run(PROFILE_UPSERT_SQL, profile_params(&profile, &now)?)
                    .seal()?;
                record_shipped(&tx, PROFILE_SEED_SET, &profile.name, &hash, &now)?;
                commit_migration_tx(tx)
            })
            .await
    }
}

/// The shipped default profiles: ordinary rows the user edits or removes like any other.
/// Hylla ships them so a fresh install can spawn a harness; which harness, flags and model
/// placement are this file's declaration, never a compiled value.
pub const SEED_HARNESS_PROFILES: &str = include_str!("../seed/harness_profiles.json");

/// The set a shipped profile's `<set>/<key>` id names.
pub const PROFILE_SEED_SET: &str = "harness_profiles";

/// One shipped profile as [`SEED_HARNESS_PROFILES`] writes it. `deny_unknown_fields`, so a
/// misspelled key refuses the seed rather than shipping a profile missing a declaration.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedProfile {
    name: String,
    declaration: SeedDeclaration,
    /// What earlier releases wrote under this name, so a row still holding one is known
    /// unedited even though no hash was recorded when it was written.
    previously_shipped: Vec<SeedDeclaration>,
}

/// The declared columns of one profile, exactly as the conffile hash covers them.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedDeclaration {
    argv: Vec<String>,
    /// Absent from what earlier releases shipped, which passed nothing.
    #[serde(default)]
    env_names: Vec<String>,
    cwd: Option<String>,
    config_dir: String,
    mcp_seed: Option<Json>,
    output_mode: String,
    timeout_ms: u64,
    api_auth_mode: String,
    api_key_env_var: Option<String>,
    api_base_url: Option<String>,
}

impl SeedDeclaration {
    fn into_profile(self, name: &str) -> Result<HarnessProfile, SettingsError> {
        let bad = |field: &str, raw: &str| {
            SettingsError::CorruptRow(format!(
                "shipped harness profile {name:?}: unknown {field} {raw:?}"
            ))
        };
        Ok(HarnessProfile {
            name: name.to_owned(),
            argv: self.argv,
            env: BTreeMap::new(),
            env_names: self.env_names,
            cwd: self.cwd.map(Utf8PathBuf::from),
            config_dir: Utf8PathBuf::from(self.config_dir),
            mcp_seed: self.mcp_seed,
            output_mode: OutputMode::declared(&self.output_mode)
                .ok_or_else(|| bad("output_mode", &self.output_mode))?,
            timeout_ms: self.timeout_ms,
            api_auth_mode: ApiAuthMode::declared(&self.api_auth_mode)
                .ok_or_else(|| bad("api_auth_mode", &self.api_auth_mode))?,
            api_key_env_var: self.api_key_env_var,
            api_base_url: self.api_base_url,
            updated_at: OffsetDateTime::UNIX_EPOCH,
        })
    }
}

/// A shipped profile, parsed, plus the hashes of what earlier releases shipped under its name.
struct ShippedProfile {
    profile: HarnessProfile,
    previously_shipped: Vec<String>,
}

/// Parses [`SEED_HARNESS_PROFILES`].
fn shipped_profiles() -> Result<Vec<ShippedProfile>, SettingsError> {
    let seeds: Vec<SeedProfile> = serde_json::from_str(SEED_HARNESS_PROFILES)?;
    seeds
        .into_iter()
        .map(|s| {
            let previously_shipped = s
                .previously_shipped
                .into_iter()
                .map(|d| canonical_hash(&declared_json(&d.into_profile(&s.name)?)))
                .collect::<Result<Vec<_>, _>>()?;
            Ok(ShippedProfile {
                profile: s.declaration.into_profile(&s.name)?,
                previously_shipped,
            })
        })
        .collect()
}

/// The shipped profiles as rows, for a reader that needs the declaration without a database.
///
/// # Errors
/// A malformed shipped seed.
pub fn shipped_harness_profiles() -> Result<Vec<HarnessProfile>, SettingsError> {
    Ok(shipped_profiles()?.into_iter().map(|s| s.profile).collect())
}

/// The declared columns the conffile hash covers: everything but the key and the timestamp.
/// `env` is absent because no value can be stored in it.
fn declared_json(p: &HarnessProfile) -> Json {
    serde_json::json!({
        "argv": p.argv,
        "env_names": p.env_names,
        "cwd": p.cwd.as_ref().map(|c| c.as_str()),
        "config_dir": p.config_dir.as_str(),
        "mcp_seed": p.mcp_seed,
        "output_mode": p.output_mode.as_str(),
        "timeout_ms": p.timeout_ms,
        "api_auth_mode": p.api_auth_mode.as_str(),
        "api_key_env_var": p.api_key_env_var,
        "api_base_url": p.api_base_url,
    })
}

/// The conffile hash of the stored row named `name`, if one exists.
fn current_profile_hash(tx: &Transaction, name: &str) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            &format!("SELECT {PROFILE_COLUMNS} FROM harness_profiles WHERE name = ?1"),
            [Value::Text(name.to_string())],
        )
        .seal()?;
    let Some(row) = rows.next() else {
        return Ok(None);
    };
    let stored = row_to_profile(&row)?;
    Ok(Some(canonical_hash(&declared_json(&stored))?))
}

/// The `SELECT` column list — 12 names, positions `0..=11`, EXACTLY the order
/// [`row_to_profile`] indexes. Index contract: a name moved/added/removed here
/// silently misassigns every later field, so `profile_columns_index_contract`
/// locks the order against a real row's `column_name`.
///
/// `env` is ABSENT because no such column EXISTS: env VALUES are not
/// persistable (names persist, values stay in the environment),
/// so there is nothing to select and [`row_to_profile`] synthesizes the map
/// EMPTY.
const PROFILE_COLUMNS: &str = "name, argv, cwd, config_dir, mcp_seed, \
     output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at, env_names";

/// One atomic statement, so the lock retry replays it whole without partial work.
const PROFILE_UPSERT_SQL: &str = "INSERT INTO harness_profiles (
        name, argv, cwd, config_dir, mcp_seed,
        output_mode, timeout_ms, api_auth_mode, api_key_env_var, api_base_url, updated_at,
        env_names
     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
     ON CONFLICT(name) DO UPDATE SET
        argv = excluded.argv, cwd = excluded.cwd,
        config_dir = excluded.config_dir, mcp_seed = excluded.mcp_seed,
        output_mode = excluded.output_mode, timeout_ms = excluded.timeout_ms,
        api_auth_mode = excluded.api_auth_mode,
        api_key_env_var = excluded.api_key_env_var,
        api_base_url = excluded.api_base_url, updated_at = excluded.updated_at,
        env_names = excluded.env_names";

/// The `NOT EXISTS` arm makes the reference check and the delete ONE atomic
/// statement, so no write lands between the two halves. Zero rows returned
/// therefore means no such profile, a live
/// reference, OR a rival that retired the last route just late enough;
/// [`PROFILE_DELETE_CLASSIFY_SQL`] and [`classify_delete`] separate the three.
const PROFILE_DELETE_SQL: &str = "DELETE FROM harness_profiles WHERE name = ?1
     AND NOT EXISTS (SELECT 1 FROM agent_routes WHERE profile_name = ?1)
     RETURNING name";

/// Presence and referencing keys from ONE statement, so both halves are decided
/// against one snapshot, which holds against writers on other connections and
/// only those. A write on the connection running this `SELECT` is outside
/// SQLite's isolation guarantee; [`delete_with_race_retry`], not this statement,
/// is what covers it.
///
/// `is_route` is the discriminator: `0` marks the at-most-one profile row (its
/// `agent_type` is a filler the reader ignores), `1` marks a referencing key.
/// The `ORDER BY` puts the marker row first and keeps the keys ascending, which
/// is the order [`SettingsError::ProfileInUse`] documents.
const PROFILE_DELETE_CLASSIFY_SQL: &str =
    "SELECT 0 AS is_route, '' AS agent_type FROM harness_profiles WHERE name = ?1
     UNION ALL
     SELECT 1 AS is_route, agent_type FROM agent_routes WHERE profile_name = ?1
     ORDER BY is_route, agent_type";

/// Attempts one delete may spend before [`SettingsError::DeleteRaceExhausted`].
///
/// Each retry re-runs the DELETE, so one `Raced` pass costs one attempt: the
/// budget is spent only by racing that keeps recurring.
const DELETE_RACE_MAX_ATTEMPTS: usize = 8;

/// What one delete attempt observed. `Raced` is the state a route listing alone
/// cannot express: nothing deleted, nothing referencing, and the profile still
/// there.
#[derive(Debug, PartialEq, Eq)]
enum DeleteOutcome {
    /// The DELETE removed the row.
    Removed,
    /// The classification saw no profile row.
    Absent,
    /// Routes name the profile; keys ascending.
    InUse(Vec<String>),
    /// Present, unreferenced, and not removed. Reached by a rival that retired
    /// the last route or one that CREATED the profile between the DELETE and
    /// the classifying `SELECT`.
    Raced,
}

/// Decides one attempt's outcome from what it measured, with no IO and no race.
///
/// Extracted because its inputs are trivially constructible while the window
/// that produces them is not: every arm is decidable exactly without staging a
/// rival, which is what the caller's whole-domain oracle rests on.
///
/// Total over all eight input shapes, including the `affected > 0` ones the
/// caller now short-circuits: branch ORDER is the property under test, and an
/// arm removed for being unreachable stops witnessing it.
fn classify_delete(affected: u64, profile_present: bool, route_keys: Vec<String>) -> DeleteOutcome {
    if affected > 0 {
        DeleteOutcome::Removed
    } else if !route_keys.is_empty() {
        DeleteOutcome::InUse(route_keys)
    } else if profile_present {
        DeleteOutcome::Raced
    } else {
        DeleteOutcome::Absent
    }
}

/// Runs `attempt` until it settles, capped at [`DELETE_RACE_MAX_ATTEMPTS`].
///
/// Generic over the attempt so the cap is lockable without a race: the real
/// caller passes [`SettingsDb::harness_delete_attempt`].
async fn delete_with_race_retry<Attempt, AttemptFuture>(
    name: &str,
    mut attempt: Attempt,
) -> Result<bool, SettingsError>
where
    Attempt: FnMut() -> AttemptFuture,
    AttemptFuture: Future<Output = Result<DeleteOutcome, SettingsError>>,
{
    for _ in 0..DELETE_RACE_MAX_ATTEMPTS {
        match attempt().await? {
            DeleteOutcome::Removed => return Ok(true),
            DeleteOutcome::Absent => return Ok(false),
            DeleteOutcome::InUse(agent_types) => {
                return Err(SettingsError::ProfileInUse {
                    name: name.to_owned(),
                    agent_types,
                });
            }
            // Yield: on a single-threaded runtime a tight retry can spend the
            // whole budget without the rival ever reaching the executor.
            DeleteOutcome::Raced => tokio::task::yield_now().await,
        }
    }
    Err(SettingsError::DeleteRaceExhausted {
        name: name.to_owned(),
        attempts: DELETE_RACE_MAX_ATTEMPTS,
    })
}

/// Preflight: refuses a profile carrying env VALUES (names
/// persist, values stay in the environment). No plaintext `env` column exists,
/// so without this fail-loud refusal a caller's values would vanish SILENTLY —
/// the write would succeed and the round-trip would just come back empty, which
/// is exactly the silent default-coercion the fail-loud rule forbids.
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
/// compiled guess about what a secret looks like. `tests/it/argv_on_disk.rs` locks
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
        env_names: _,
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

/// Preflight: refuses an `env_names` element that is not a canonical variable
/// NAME, through the same [`EnvVarName::parse`] the spawn resolves it with, so a
/// stored name is one the spawn can read. The rejected element is never
/// rendered: a pasted value would come straight back out.
fn reject_non_name_env_names(profile: &HarnessProfile) -> Result<(), SettingsError> {
    for (position, declared) in profile.env_names.iter().enumerate() {
        if let Err(source) = EnvVarName::parse(ENV_NAMES_COLUMN, declared.clone()) {
            return Err(SettingsError::InvalidProfileEnvName {
                position,
                source: Box::new(source),
            });
        }
    }
    Ok(())
}

/// Declaration-site label handed to the validator for a refused `env_names`.
const ENV_NAMES_COLUMN: &str = "env_names";

/// Decodes a stored `env_names` array untyped, as `argv` is, so no stored
/// element renders into the error.
fn decode_names(name: &str, raw: &str) -> Result<Vec<String>, SettingsError> {
    let Ok(Json::Array(items)) = serde_json::from_str::<Json>(raw) else {
        return Err(SettingsError::CorruptRow(format!(
            "harness_profiles.env_names is not a JSON array for profile {name:?}"
        )));
    };
    items
        .into_iter()
        .map(|item| match item {
            Json::String(s) => Ok(s),
            _ => Err(SettingsError::CorruptRow(format!(
                "harness_profiles.env_names holds a non-string element for profile {name:?}"
            ))),
        })
        .collect()
}

/// [`PROFILE_UPSERT_SQL`]'s bound parameters for `profile`, stamped `now`.
fn profile_params(profile: &HarnessProfile, now: &str) -> Result<Vec<Value>, SettingsError> {
    let mcp_seed = profile
        .mcp_seed
        .as_ref()
        .map(serde_json::to_string)
        .transpose()?;
    Ok(vec![
        Value::Text(profile.name.clone()),
        Value::Text(serde_json::to_string(&profile.argv)?),
        opt_text(profile.cwd.as_ref().map(|p| p.as_str().to_string())),
        Value::Text(profile.config_dir.as_str().to_string()),
        opt_text(mcp_seed),
        Value::Text(profile.output_mode.as_str().to_string()),
        Value::Integer(profile.timeout_ms as i64),
        Value::Text(profile.api_auth_mode.as_str().to_string()),
        opt_text(profile.api_key_env_var.clone()),
        opt_text(profile.api_base_url.clone()),
        Value::Text(now.to_owned()),
        Value::Text(serde_json::to_string(&profile.env_names)?),
    ])
}

/// Maps an optional string to a nullable [`Value`].
fn opt_text(v: Option<String>) -> Value {
    match v {
        Some(s) => Value::Text(s),
        None => Value::Null,
    }
}

/// Reconstructs a [`HarnessProfile`] from a [`PROFILE_COLUMNS`]-shaped row.
/// `env` is not among those columns and is reconstructed as an empty map;
/// `mcp_seed` is re-parsed from the stored JSON and returned. Refusal of env
/// VALUES lives on the WRITE path
/// ([`reject_env_values`], walking a seed via [`collect_declared_env_names`]).
fn row_to_profile(row: &Row) -> Result<HarnessProfile, SettingsError> {
    let name: String = row.get(0).seal()?;
    let argv_json: String = row.get(1).seal()?;
    let cwd: Option<String> = row.get(2).seal()?;
    let config_dir: String = row.get(3).seal()?;
    let mcp_seed: Option<String> = row.get(4).seal()?;
    let output_mode: String = row.get(5).seal()?;
    let timeout_ms: i64 = row.get(6).seal()?;
    let api_auth_mode: String = row.get(7).seal()?;
    let api_key_env_var: Option<String> = row.get(8).seal()?;
    let api_base_url: Option<String> = row.get(9).seal()?;
    let updated_at: String = row.get(10).seal()?;
    let env_names_json: String = row.get(11).seal()?;

    let timeout_ms = u64::try_from(timeout_ms).map_err(|_| {
        SettingsError::CorruptRow(format!("negative stored timeout_ms: {timeout_ms}"))
    })?;

    // A TYPED decode (`from_str::<Vec<String>>`) embeds the offending stored
    // VALUE in its serde message, so stored content would render into an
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

    let env_names = decode_names(&name, &env_names_json)?;

    Ok(HarnessProfile {
        name,
        argv,
        env: BTreeMap::new(),
        env_names,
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

/// The token a profile's `argv` writes where a route's model belongs. Hylla knows no harness's
/// model flag: the user writes `--model {model}`, `-m {model}` or `--model={model}` as their
/// harness spells it, and the route resolver fills the token from the route's declared model, so
/// the model a route names is the model its harness runs.
pub const MODEL_PLACEHOLDER: &str = "{model}";

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AgentRouteRow;
    use crate::retry::contention::{
        hold_write_lock_forever, open_contending_pair, release_write_lock,
    };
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
            env_names: vec!["PATH".into(), "HOME".into()],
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

    /// Round-tripping a populated `env` would LOCK IN persisting env VALUES to a
    /// plaintext column, so the assertion runs the other way: the
    /// write is REFUSED, names-only, with no value in the rendered error and no
    /// row left behind.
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

    /// An EMPTY env still round-trips through the upsert path, preserving the
    /// argv array (order + embedded spaces) and every other field.
    #[tokio::test]
    async fn profile_roundtrip_preserves_argv_with_empty_env() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut p = sample("claude", 90_000);
        p.env.clear();
        db.harness_upsert(&p).await.expect("upsert");
        let got = db.harness_get("claude").await.expect("get").expect("some");

        assert_eq!(got.argv, p.argv);
        assert!(got.env.is_empty());
        assert_eq!(got.env_names, p.env_names);
        assert_eq!(got.cwd, p.cwd);
        assert_eq!(got.config_dir, p.config_dir);
        assert_eq!(got.mcp_seed, p.mcp_seed);
        assert_eq!(got.output_mode, p.output_mode);
        assert_eq!(got.timeout_ms, p.timeout_ms);
        assert_eq!(got.api_auth_mode, p.api_auth_mode);
        assert_eq!(got.api_key_env_var, p.api_key_env_var);
        assert_eq!(got.api_base_url, p.api_base_url);
    }

    /// A no-auth declaration is legal input, so it must survive a write and a
    /// read. Refusing it on the way back out would make a local endpoint
    /// undeclarable.
    #[tokio::test]
    async fn no_auth_profile_roundtrips() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut p = sample("ollama", 90_000);
        p.env.clear();
        p.api_auth_mode = ApiAuthMode::None;
        p.api_key_env_var = None;

        db.harness_upsert(&p).await.expect("upsert");
        let got = db.harness_get("ollama").await.expect("get").expect("some");

        assert_eq!(got.api_auth_mode, ApiAuthMode::None);
        assert_eq!(got.api_key_env_var, None);
        assert_eq!(got.argv, p.argv);
        assert_eq!(got.timeout_ms, p.timeout_ms);
        assert_eq!(got.api_base_url, p.api_base_url);
    }

    /// With no `env` column the leak is designed out rather than filtered out,
    /// which leaves two things to lock: `env` cannot come back through the
    /// schema, and `row_to_profile` maps every remaining position correctly with
    /// `env` synthesized EMPTY. The raw INSERT reaches the read path without
    /// passing the write path's guards.
    #[tokio::test]
    async fn read_path_yields_empty_env_after_v10_drop() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let cols = db
            .conn()
            .query("PRAGMA table_info(harness_profiles)", ())
            .await
            .expect("pragma");
        for row in cols {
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

    /// INDEX-DRIFT LOCK: asserts the live `SELECT`'s column
    /// NAMES at positions 0..=11 via `Row::column_name`. A
    /// round-trip cannot catch an off-by-one between type-compatible columns
    /// (e.g. `cwd`/`config_dir`), so the contract is pinned by name.
    #[tokio::test]
    async fn profile_columns_index_contract() {
        assert_eq!(PROFILE_COLUMNS.split(',').count(), 12);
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
        let row = rows.next().expect("seeded row");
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
            "env_names",
        ];
        assert_eq!(row.column_count(), 12);
        for (i, name) in expected.iter().enumerate() {
            assert_eq!(row.column_name(i), Some(*name), "column {i} drifted");
        }
    }

    /// Deleting a profile an `agent_routes` row still names is refused with the
    /// referencing KEYS, the referent survives, and clearing the route makes the
    /// same delete succeed — so the refusal is the reference and not a broken
    /// delete door. The second route on a DIFFERENT profile is the
    /// discrimination: `agent_types` reporting every route rather than the
    /// referencing ones would show here. Sentinels in the route's argv and
    /// env-NAME columns catch a refusal widened past the keys.
    ///
    /// TWO routes name the profile, seeded in the order that INVERTS their sort,
    /// so the documented ascending order is falsifiable: a one-element vector is
    /// sorted under every ORDER BY, including none at all.
    #[tokio::test]
    async fn harness_delete_refuses_a_profile_an_agent_route_still_names() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_harness_profiles().await.expect("seed");
        let route = |agent_type: &str, profile: &str| AgentRouteRow {
            agent_type: agent_type.to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: Some(profile.to_owned()),
            model: "opus".to_owned(),
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["--ARGV-SENTINEL".to_owned()],
            upstream_env_names: vec!["ENV_NAME_SENTINEL".to_owned()],
            updated_at: OffsetDateTime::UNIX_EPOCH,
            deny_set_ref: None,
            effort: None,
            max_turns: None,
        };
        db.routes_set(&route("enricher", "claude"))
            .await
            .expect("route on claude");
        db.routes_set(&route("auditor", "claude"))
            .await
            .expect("second route on claude");
        db.routes_set(&route("judge", "codex"))
            .await
            .expect("route on codex");

        let err = db.harness_delete("claude").await.expect_err("must refuse");
        let SettingsError::ProfileInUse { name, agent_types } = &err else {
            panic!("wrong variant: {err:?}");
        };
        assert_eq!(name, "claude");
        assert_eq!(
            agent_types,
            &vec!["auditor".to_string(), "enricher".to_string()]
        );
        let rendered = format!("{err}|{err:?}");
        for leaked in ["--ARGV-SENTINEL", "ENV_NAME_SENTINEL", "researcher", "opus"] {
            assert!(
                !rendered.contains(leaked),
                "refusal leaked a non-key column {leaked:?}: {rendered}"
            );
        }
        assert!(
            db.harness_get("claude").await.expect("get").is_some(),
            "a refused delete must leave the referent in place"
        );

        db.conn()
            .execute("DELETE FROM agent_routes WHERE profile_name = 'claude'", ())
            .await
            .expect("drop the references");
        assert!(
            db.harness_delete("claude").await.expect("control"),
            "an unreferenced profile still deletes"
        );
        assert!(db.harness_get("claude").await.expect("get").is_none());
    }

    /// A pasted credential long enough to be a secret is refused, and the ROW
    /// IS ABSENT afterwards: an error return alone would still admit a partial
    /// upsert. Real on-disk db, read back through the engine itself.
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
        let row = rows.next().expect("one row");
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
            "HYLLA_APNS_KEY_ID",
            hylla_config::DATA_DIR_VAR,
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

    /// A person's own `HYLLA_`-prefixed variable is declared as it is, in both name fields;
    /// only Hylla's own listed names are refused.
    #[tokio::test]
    async fn a_hylla_prefixed_variable_is_declared_as_it_is() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut p = sample("hylla-prefixed", 90_000);
        p.env.clear();
        p.api_key_env_var = Some("HYLLA_APNS_KEY_ID".to_owned());
        p.env_names = vec!["HYLLA_APNS_KEY_PATH".to_owned()];
        db.harness_upsert(&p)
            .await
            .expect("a HYLLA_ name is accepted");

        let mut reserved = sample("reserved", 90_000);
        reserved.env.clear();
        reserved.env_names = vec![hylla_config::DATA_DIR_VAR.to_owned()];
        assert!(
            matches!(
                db.harness_upsert(&reserved).await,
                Err(SettingsError::InvalidProfileEnvName { .. })
            ),
            "the state root stays Hylla's own"
        );
    }

    mod real_wait {
        use super::*;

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
                .raw_execute_batch("BEGIN IMMEDIATE")
                .await
                .expect("hold independent file write lock");
            holder
                .conn()
                .raw_execute("DELETE FROM harness_profiles WHERE name = 'nobody'", ())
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
                .raw_execute_batch("COMMIT")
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

        /// A contended `harness_delete` removes its row only BECAUSE it retried.
        ///
        /// The holder is released from INSIDE `on_retry`, so the observed count is
        /// the oracle: a removed row alone is satisfied by an uncontended first try,
        /// which is what an unbudgeted path would also produce whenever the race is
        /// lost. Ordering the release by the budget removes the race entirely.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn harness_delete_retries_a_real_second_connection_lock() {
            let (_dir, holder, contender) = open_contending_pair().await;
            holder
                .seed_default_harness_profiles()
                .await
                .expect("seed rows to delete");
            hold_write_lock_forever(&holder).await;

            let retries = std::cell::Cell::new(0_u32);
            let removed = contender
                .harness_delete_with_retry_observer("claude", |attempt| {
                    retries.set(retries.get() + 1);
                    let holder = &holder;
                    // Only the FIRST: a second COMMIT on a connection whose
                    // transaction already closed is not a lock error, so it would
                    // panic in the helper and hide the count this test asserts.
                    async move {
                        if attempt == 1 {
                            release_write_lock(holder).await;
                        }
                    }
                })
                .await
                .expect("a lock clearing inside the budget must remove the row");

            assert!(removed);
            assert_eq!(retries.get(), 1, "the delete must really have met the lock");
            assert!(
                holder
                    .harness_get("claude")
                    .await
                    .expect("read back")
                    .is_none()
            );
        }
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

    /// Seeding creates exactly the shipped profiles; re-seed inserts none and
    /// does not clobber a user-modified row, which it names as kept.
    #[tokio::test]
    async fn seed_is_idempotent_and_non_clobbering() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let shipped = shipped_harness_profiles().expect("shipped seed parses");
        let n = db.seed_default_harness_profiles().await.expect("seed");
        assert_eq!(n.inserted.len(), shipped.len());
        assert_eq!(
            db.harness_list(None).await.expect("list").items.len(),
            shipped.len()
        );

        // User modifies the claude profile.
        let mut edited = db.harness_get("claude").await.expect("get").expect("some");
        edited.timeout_ms = 5_000;
        edited.argv = vec!["claude".into(), "--custom".into()];
        db.harness_upsert(&edited).await.expect("edit");

        // Re-seed: nothing inserted or replaced, user edit intact and reported.
        let n2 = db.seed_default_harness_profiles().await.expect("re-seed");
        assert!(n2.inserted.is_empty() && n2.updated.is_empty(), "{n2:?}");
        assert_eq!(n2.edited_kept, vec!["claude".to_string()]);
        let after = db.harness_get("claude").await.expect("get").expect("some");
        assert_eq!(after.timeout_ms, 5_000);
        assert_eq!(
            after.argv,
            vec!["claude".to_string(), "--custom".to_string()]
        );
    }

    /// The previously shipped `claude` row, exactly as an older release wrote
    /// it with no seed record — the shape an existing install holds.
    async fn plant_old_claude_default(db: &SettingsDb) {
        db.conn()
            .execute(
                "INSERT INTO harness_profiles (
                    name, argv, cwd, config_dir, mcp_seed, output_mode, timeout_ms,
                    api_auth_mode, api_key_env_var, api_base_url, updated_at
                 ) VALUES ('claude', '[\"claude\",\"-p\"]', NULL, 'claude', NULL, 'json',
                           120000, 'subscription', NULL, NULL, '1970-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("plant the old default");
    }

    /// THE UPGRADE ORACLE: an existing install's UNEDITED old `claude` default
    /// (no seed record, no model placement) is replaced by the shipped one, so
    /// a route over it can place its model. The control arm: the same row with
    /// ONE byte edited is kept and reported, never overwritten.
    #[tokio::test]
    async fn an_unedited_old_default_upgrades_and_an_edited_one_is_kept() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        plant_old_claude_default(&db).await;
        let report = db.seed_default_harness_profiles().await.expect("seed");
        assert_eq!(report.updated, vec!["claude".to_string()], "{report:?}");
        let upgraded = db.harness_get("claude").await.expect("get").expect("some");
        let shipped = shipped_harness_profiles()
            .expect("parse")
            .into_iter()
            .find(|p| p.name == "claude")
            .expect("claude ships");
        assert_eq!(upgraded.argv, shipped.argv);
        assert!(
            upgraded.argv.iter().any(|a| a.contains(MODEL_PLACEHOLDER)),
            "the upgraded row must place the model: {:?}",
            upgraded.argv
        );
        // Settled: a second seed finds the shipped body and does nothing.
        let again = db.seed_default_harness_profiles().await.expect("re-seed");
        assert_eq!(again, ShippedSeedReport::default());

        let db = SettingsDb::open_in_memory().await.expect("open");
        plant_old_claude_default(&db).await;
        db.conn()
            .execute(
                "UPDATE harness_profiles SET timeout_ms = 120001 WHERE name = 'claude'",
                (),
            )
            .await
            .expect("edit one field");
        let report = db.seed_default_harness_profiles().await.expect("seed");
        assert_eq!(report.edited_kept, vec!["claude".to_string()], "{report:?}");
        assert!(report.updated.is_empty(), "{report:?}");
        let kept = db.harness_get("claude").await.expect("get").expect("some");
        assert_eq!(kept.argv, vec!["claude".to_string(), "-p".to_string()]);
        assert_eq!(kept.timeout_ms, 120_001);
    }

    /// An install seeded with the `omp` default that pinned GLM in argv holds a
    /// model the route cannot replace; unedited, it must upgrade to the body
    /// that places the route's model.
    #[tokio::test]
    async fn the_glm_pinned_omp_default_upgrades_to_place_the_model() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .execute(
                "INSERT INTO harness_profiles (
                    name, argv, cwd, config_dir, mcp_seed, output_mode, timeout_ms,
                    api_auth_mode, api_key_env_var, api_base_url, updated_at
                 ) VALUES ('omp', '[\"omp\",\"-p\",\"--model=z-ai/glm-5.3-flash@together\"]',
                           NULL, 'omp', NULL, 'text', 120000, 'api_key', 'OPENROUTER_API_KEY',
                           'https://openrouter.ai/api/v1', '1970-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("plant the GLM-pinned default");
        let report = db.seed_default_harness_profiles().await.expect("seed");
        assert_eq!(report.updated, vec!["omp".to_string()], "{report:?}");
        let upgraded = db.harness_get("omp").await.expect("get").expect("some");
        assert!(
            upgraded.argv.iter().any(|a| a.contains(MODEL_PLACEHOLDER)),
            "{:?}",
            upgraded.argv
        );
    }

    /// A seeded profile the user deletes stays deleted: the conffile rule
    /// never resurrects it.
    #[tokio::test]
    async fn a_deleted_seeded_profile_stays_deleted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_harness_profiles().await.expect("seed");
        assert!(db.harness_delete("omp").await.expect("delete"));
        let report = db.seed_default_harness_profiles().await.expect("re-seed");
        assert_eq!(report, ShippedSeedReport::default());
        assert!(db.harness_get("omp").await.expect("get").is_none());
    }

    /// `seed_default_harness_profiles` guards with the SAME preflight.
    /// It has no argument, and the shipped seed is a compiled-in file, so a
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

    /// Every shipped default is env-empty, so the seed
    /// still inserts every one. A future default gaining an env VALUE fails HERE
    /// rather than at a user's first seed.
    #[tokio::test]
    async fn seed_defaults_pass_env_guard_and_still_write() {
        let shipped = shipped_harness_profiles().expect("shipped seed parses");
        for p in &shipped {
            reject_env_values(p).expect("shipped default must carry no env values");
        }
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.seed_default_harness_profiles()
                .await
                .expect("seed")
                .inserted
                .len(),
            shipped.len()
        );
    }

    /// AUTH CONTRADICTION GUARD. `--bare` makes claude
    /// read ONLY `ANTHROPIC_API_KEY`/apiKeyHelper — OAuth + keychain never read.
    /// A seed declaring [`ApiAuthMode::Subscription`] while passing `--bare`
    /// authenticates by NEITHER path, and a seed PERSISTS into settings.db.
    /// Covers EVERY seeded profile so a future edit cannot reintroduce it.
    #[test]
    fn no_seeded_subscription_profile_passes_bare() {
        let profiles = shipped_harness_profiles().expect("shipped seed parses");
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

    /// Type-level proof: destructuring EVERY field of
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
            env_names: _,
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
        let rows = db
            .conn()
            .query("PRAGMA table_info(harness_profiles)", ())
            .await
            .expect("pragma");
        let cols: Vec<String> = rows
            .map(|row| row.get::<String>(1).expect("col name"))
            .collect();
        assert!(cols.contains(&"api_key_env_var".to_string()));
        // `env` belongs in this list because the write path refuses its VALUES
        // by variable NAME (`reject_env_values`), and the destructure above
        // spells `env: _`, so omitting it here leaves the test vacuous on a
        // field that screen already covers. `argv` is stored as declared
        // (`tests/it/argv_on_disk.rs`), so a column-NAME denylist settles nothing
        // about what a column CONTAINS.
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

    /// All EIGHT shapes of (affected, present, keys), so no reordering of the
    /// branches survives. The `Raced` arm is the one that mattered: a zero-row
    /// delete over a PRESENT unreferenced profile means a rival wrote inside
    /// the delete/classify window, and reporting that as `Absent` tells the
    /// caller a live profile does not exist. A rival CREATING the profile and a
    /// rival retiring its last route present that identical measurement, and
    /// this pure fn holds no state that could tell them apart, so `Raced` — a
    /// retry — is the only answer either can get. The two shapes carrying keys
    /// over an absent profile row are what `agent_routes`' foreign key exists
    /// to refuse — and the pragma arming it is per-connection — so they are
    /// pinned anyway: the function stays total and the branch order observable.
    #[test]
    fn classify_delete_decides_every_shape_of_its_domain() {
        // Deleted: the DELETE's own NOT EXISTS arm already proved no route
        // named it, so presence and keys cannot outvote it.
        assert_eq!(classify_delete(1, false, vec![]), DeleteOutcome::Removed);
        assert_eq!(classify_delete(1, true, vec![]), DeleteOutcome::Removed);
        assert_eq!(
            classify_delete(1, true, vec!["enricher".to_owned()]),
            DeleteOutcome::Removed
        );
        assert_eq!(
            classify_delete(1, false, vec!["enricher".to_owned()]),
            DeleteOutcome::Removed
        );

        // Not deleted: keys refuse, presence alone races, neither is absence.
        assert_eq!(
            classify_delete(0, true, vec!["enricher".to_owned()]),
            DeleteOutcome::InUse(vec!["enricher".to_owned()])
        );
        assert_eq!(classify_delete(0, true, vec![]), DeleteOutcome::Raced);
        assert_eq!(classify_delete(0, false, vec![]), DeleteOutcome::Absent);
        assert_eq!(
            classify_delete(0, false, vec!["enricher".to_owned()]),
            DeleteOutcome::InUse(vec!["enricher".to_owned()])
        );
    }

    /// The retry bound is the cap and nothing looser: a permanently racing
    /// classification is attempted exactly [`DELETE_RACE_MAX_ATTEMPTS`] times
    /// and then fails loud carrying that same count, so an unbounded loop and
    /// an off-by-one both show. A stub attempt supplies the `Raced` verdict
    /// directly: the cap is the property, not the window that reaches it.
    #[tokio::test]
    async fn delete_race_retry_attempts_exactly_the_cap_then_fails_loud() {
        let mut attempts = 0usize;
        let err = delete_with_race_retry("claude", || {
            attempts += 1;
            std::future::ready(Ok(DeleteOutcome::Raced))
        })
        .await
        .expect_err("a permanent race must exhaust");
        assert_eq!(attempts, DELETE_RACE_MAX_ATTEMPTS);
        let SettingsError::DeleteRaceExhausted { name, attempts: n } = &err else {
            panic!("wrong variant: {err:?}");
        };
        assert_eq!(name, "claude");
        assert_eq!(*n, DELETE_RACE_MAX_ATTEMPTS);
    }

    /// A verdict reached before the cap returns it rather than burning the
    /// budget: the loop retries the race and nothing else.
    #[tokio::test]
    async fn delete_race_retry_returns_the_first_settled_verdict() {
        let mut attempts = 0usize;
        let removed = delete_with_race_retry("claude", || {
            attempts += 1;
            std::future::ready(Ok(if attempts == 1 {
                DeleteOutcome::Raced
            } else {
                DeleteOutcome::Removed
            }))
        })
        .await
        .expect("a settled verdict must return");
        assert!(removed);
        assert_eq!(attempts, 2);
    }

    /// A misspelled key in a shipped declaration refuses the seed rather than
    /// shipping a profile silently missing that declaration. Control: the same
    /// document with the key spelled right parses.
    #[test]
    fn seed_declaration_refuses_an_unknown_key() {
        let doc = |key: &str| {
            format!(
                r#"{{"argv":["claude"],"{key}":["PATH"],"cwd":null,"config_dir":"c",
                    "mcp_seed":null,"output_mode":"json","timeout_ms":1,
                    "api_auth_mode":"subscription","api_key_env_var":null,
                    "api_base_url":null}}"#
            )
        };
        serde_json::from_str::<SeedDeclaration>(&doc("env_names")).expect("control parses");
        let err = serde_json::from_str::<SeedDeclaration>(&doc("env_nmaes"))
            .err()
            .expect("a misspelled key must refuse");
        assert!(err.to_string().contains("env_nmaes"), "{err}");
    }

    /// The same guard one level up: a misspelled key beside `declaration`
    /// refuses the shipped seed rather than being dropped. The control is the
    /// shipped file itself, so the refusal can only come from the added key.
    #[test]
    fn seed_profile_refuses_an_unknown_key() {
        serde_json::from_str::<Vec<SeedProfile>>(SEED_HARNESS_PROFILES).expect("control parses");
        let mut doc: Json = serde_json::from_str(SEED_HARNESS_PROFILES).expect("json");
        doc[0]["previously_shiped"] = Json::Array(Vec::new());
        let err = serde_json::from_value::<Vec<SeedProfile>>(doc)
            .err()
            .expect("a misspelled key must refuse");
        assert!(err.to_string().contains("previously_shiped"), "{err}");
    }

    /// Every shipped profile passes `PATH` and `HOME`: the spawn clears the
    /// environment, so without them a bare program name is never found and a
    /// subscription harness finds no login.
    #[test]
    fn every_shipped_profile_passes_path_and_home() {
        for p in shipped_harness_profiles().expect("parse") {
            for name in ["PATH", "HOME"] {
                assert!(
                    p.env_names.iter().any(|n| n == name),
                    "{} must pass {name}: {:?}",
                    p.name,
                    p.env_names
                );
            }
        }
    }

    /// Claude Code finds its OAuth login by `USER`: under a cleared environment
    /// with only `PATH` and `HOME` it answers "Not logged in" before any model call.
    #[test]
    fn the_shipped_claude_profile_passes_user() {
        let claude = shipped_harness_profiles()
            .expect("parse")
            .into_iter()
            .find(|p| p.name == "claude")
            .expect("claude ships");
        assert!(
            claude.env_names.iter().any(|n| n == "USER"),
            "{:?}",
            claude.env_names
        );
    }

    /// An install still holding the `PATH`+`HOME` claude default, unedited, upgrades
    /// to the body that passes `USER`; otherwise every existing install keeps the
    /// profile that cannot log in.
    #[tokio::test]
    async fn the_path_home_claude_default_upgrades_to_pass_user() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut old = shipped_harness_profiles()
            .expect("parse")
            .into_iter()
            .find(|p| p.name == "claude")
            .expect("claude ships");
        old.env_names = vec!["PATH".into(), "HOME".into()];
        db.harness_upsert(&old)
            .await
            .expect("plant the old default");
        let report = db.seed_default_harness_profiles().await.expect("seed");
        assert_eq!(report.updated, vec!["claude".to_string()], "{report:?}");
        let upgraded = db.harness_get("claude").await.expect("get").expect("some");
        assert_eq!(upgraded.env_names, vec!["PATH", "HOME", "USER"]);
    }

    /// A value pasted where a NAME belongs is refused before any write, the
    /// refusal carries neither the value nor any other element, and no row is
    /// left behind.
    #[tokio::test]
    async fn upsert_refuses_a_non_name_env_name_and_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut p = sample("claude", 90_000);
        p.env.clear();
        let pasted = "sk-proj-9x4tvb8cnh3glw6ryd1ejf5au0koi2ps";
        p.env_names = vec!["PATH".into(), pasted.into()];

        let err = db.harness_upsert(&p).await.expect_err("must reject");
        assert!(
            matches!(
                err,
                SettingsError::InvalidProfileEnvName { position: 1, .. }
            ),
            "{err:?}"
        );
        assert!(!format!("{err}{err:?}").contains(pasted));
        assert!(db.harness_get("claude").await.expect("get").is_none());

        p.env_names = vec!["PATH".into()];
        db.harness_upsert(&p)
            .await
            .expect("control: a name is accepted");
    }

    /// A row that predates the column reads back passing nothing: the default
    /// is `'[]'`, never a guess at what the user wanted passed.
    #[tokio::test]
    async fn a_row_without_env_names_passes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        plant_old_claude_default(&db).await;
        let got = db.harness_get("claude").await.expect("get").expect("some");
        assert!(got.env_names.is_empty(), "{:?}", got.env_names);
    }
}
