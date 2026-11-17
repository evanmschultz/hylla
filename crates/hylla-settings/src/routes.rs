//! The `agent_routes` repo: the user-DECLARED binding from an `agent_type` to
//! the harness profile, model, sealed base policy and upstream command a spawn
//! uses (DL-188).
//!
//! Storage only. LOWERING a row into `hylla_harness::AgentRoute` is a
//! consumer's job in a wiring crate; keeping it out of here preserves the
//! `settings.db` boundary this crate owns — schema plus typed CRUD, nothing
//! that resolves policy.
//!
//! Secrets: [`AgentRouteRow::upstream_env_names`] holds variable NAMES.
//! Values are read from the environment at spawn time.

use hylla_config::EnvVarName;
use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::{
    LagomAsset, SealDriverError, SettingsDb, SettingsError,
    db::{Query, Row, Transaction, Value},
    migrate::{begin_migration_tx, commit_migration_tx},
    retry::{count_returned_with_lock_retry, execute_with_lock_retry},
    seed::{
        Conffile, ShippedDifference, ShippedSeedReport, canonical_hash, conffile_verdict,
        record_shipped, seed_read_first, shipped_row_id, unreadable,
    },
    util,
    util::Listing,
};

/// An [`AgentRouteRow::upstream_command`] of exactly this token names the Hylla binary of the host
/// starting the run, filled in by that host. A desktop-only install has no `hylla` on `PATH`, so a
/// route that meant "this Hylla" by the bare name would not start there.
pub const HYLLA_PLACEHOLDER: &str = "{hylla}";

/// The shipped default routes: ordinary rows the user edits or removes like any other. A default
/// ships so a fresh install can run its own summaries; nothing reads this file after seeding.
const SEED_AGENT_ROUTES: &str = include_str!("../seed/agent_routes.json");

/// One shipped route as written in [`SEED_AGENT_ROUTES`]. `deny_unknown_fields`, so a misspelled
/// key refuses the seed rather than shipping a route missing a declaration.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedRoute {
    agent_type: String,
    kind: String,
    #[serde(default)]
    profile_name: Option<String>,
    model: String,
    base_policy_ref: String,
    deny_set_ref: String,
    upstream_command: String,
    upstream_args: Vec<String>,
    upstream_env_names: Vec<String>,
    #[serde(default)]
    effort: Option<String>,
    #[serde(default)]
    max_turns: Option<u32>,
}

/// One declared route, keyed by [`AgentRouteRow::agent_type`].
///
/// EXACTLY the twelve persisted columns besides `uuid`. A field of `hylla_harness::AgentRoute`
/// absent here is absent because it is not per-route state — adding a column to
/// hold one would mint the compiled-in policy the hardcode-nothing rule forbids, or a second
/// source of truth for something `harness_profiles` or the sealed policy
/// already owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRouteRow {
    /// The declaration key a caller resolves a spawn by.
    pub agent_type: String,
    /// Harness kind label, kept verbatim: no compiled vocabulary decides which
    /// kinds exist, and it is NOT derivable from the profile —
    /// `harness_profiles` stores no kind.
    pub kind: String,
    /// `harness_profiles.name` this route spawns through. The schema lets a
    /// route hold none when it holds [`AgentRouteRow::max_turns`] instead;
    /// [`SettingsDb::routes_set`] still refuses `None`, so every route a write
    /// stores names one.
    pub profile_name: Option<String>,
    /// Model id handed to the harness.
    pub model: String,
    /// Name of the lagom ceiling sealed at spawn (`hylla settings get
    /// lagom.policy.<name>`) — never the policy body, which would be a second
    /// copy free to diverge from the one the spawn resolves.
    pub base_policy_ref: String,
    /// `argv[0]` of the upstream command.
    pub upstream_command: String,
    /// Upstream arguments, stored as declared and never content-screened: an
    /// argv element has no other home, so a screen here would discard a working
    /// declaration on a guess (same boundary as
    /// `harness_profiles.argv`).
    pub upstream_args: Vec<String>,
    /// NAMES of the environment variables the upstream command needs — never
    /// their values, which have a home in the environment and never on disk:
    /// [`reject_non_name_env_names`] refuses an element that is not a canonical
    /// variable NAME ahead of serialization, so a pasted VALUE never reaches the
    /// column (locked by
    /// `routes_set_refuses_an_env_name_that_is_not_a_variable_name`). Unlike
    /// [`AgentRouteRow::upstream_args`], a screen here discards nothing a caller
    /// could have meant: an element that is not a NAME cannot resolve at spawn
    /// time either way. RESIDUAL: a SHORT name-shaped paste still passes.
    pub upstream_env_names: Vec<String>,
    /// Last-write time (UTC), set by the repo on every write.
    pub updated_at: OffsetDateTime,
    /// Name of the builtin-tool deny set (`deny_set.<name>`), on the
    /// [`AgentRouteRow::base_policy_ref`] argument: a name, never the deny list
    /// itself.
    ///
    /// `Option` is LOAD-BEARING, not ergonomics. `None` is ABSENCE — no
    /// declaration, which the resolve layer owes a fail-loud refusal. A named
    /// set that resolves to nothing is refused at the write. Collapsing absence
    /// into any default would hand back a tool policy nobody declared.
    pub deny_set_ref: Option<String>,
    /// Reasoning effort the route's harness is launched at, in the harness's own vocabulary
    /// (`low`, `high`, …) — no compiled list decides which levels exist. `None` declares none,
    /// and the harness runs its own default.
    pub effort: Option<String>,
    /// The most turns a route without a harness profile may take. The schema
    /// holds it on exactly the routes with no profile and refuses zero;
    /// [`SettingsDb::routes_set`] refuses `Some` until such a route is accepted.
    pub max_turns: Option<u32>,
}

impl AgentRouteRow {
    /// The harness profile this route names. A reader that needs a name calls
    /// this rather than filling in one nobody declared.
    ///
    /// # Errors
    /// [`SettingsError::RouteNeedsProfile`] when the route names none, which
    /// no write stores today.
    pub fn profile(&self) -> Result<&str, SettingsError> {
        route_profile(&self.agent_type, self.profile_name.as_deref())
    }
}

impl SettingsDb {
    /// Upserts a route, stamping `updated_at = now()`.
    ///
    /// # Errors
    /// [`SettingsError::RouteNeedsProfile`] when the route names no profile and
    /// [`SettingsError::UnknownRouteProfile`] when no harness profile has the
    /// route's `profile_name`, both checked first;
    /// [`SettingsError::RouteMaxTurnsNotAccepted`] when it declares `max_turns`;
    /// [`SettingsError::InvalidRouteKey`] when `agent_type` is not a usable
    /// lookup key; [`SettingsError::InvalidRouteEnvName`] when an
    /// `upstream_env_names` element is not a variable NAME;
    /// [`SettingsError::UnknownLagomAsset`] when its ceiling or deny set is not
    /// declared; JSON serialization, timestamp formatting, or driver failures.
    pub async fn routes_set(&self, route: &AgentRouteRow) -> Result<(), SettingsError> {
        self.check_route_profile(route.profile()?).await?;
        check_route_max_turns(&route.agent_type, route.max_turns)?;
        check_route_key(&route.agent_type)?;
        reject_non_name_env_names(&route.upstream_env_names)?;
        check_route_effort(route.effort.as_deref())?;
        self.check_route_assets(route).await?;
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = route_params(route, &now)?;

        execute_with_lock_retry(
            || self.conn().execute(ROUTE_UPSERT_SQL, params.clone()),
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// Refuses a route whose harness profile is not declared, naming the
    /// profile instead of letting the foreign key reach the caller as a driver
    /// fault. It runs, with the refusal of a route naming none, before every
    /// other check, so a request that fails several checks is refused for its
    /// profile first.
    ///
    /// The probe does not replace the foreign key: a profile deleted between
    /// the probe and the upsert still fails the key in the write.
    async fn check_route_profile(&self, profile_name: &str) -> Result<(), SettingsError> {
        if self.harness_get(profile_name).await?.is_none() {
            return Err(SettingsError::UnknownRouteProfile {
                profile_name: profile_name.to_owned(),
            });
        }
        Ok(())
    }

    /// Refuses a route whose ceiling or deny set resolves to nothing, so the
    /// mistake surfaces at the write rather than at the next spawn. An absent
    /// `deny_set_ref` stays absent here; lowering refuses it.
    ///
    /// RESIDUAL: not one transaction with the upsert, so a concurrent reset of
    /// a custom asset can leave the route naming nothing. Lowering then refuses
    /// it by name, which fails closed.
    async fn check_route_assets(&self, route: &AgentRouteRow) -> Result<(), SettingsError> {
        let mut named = vec![(LagomAsset::Policy, route.base_policy_ref.as_str())];
        if let Some(deny) = &route.deny_set_ref {
            named.push((LagomAsset::DenySet, deny.as_str()));
        }
        for (kind, name) in named {
            if !self.lagom_asset_declared(kind, name).await? {
                return Err(SettingsError::UnknownLagomAsset {
                    kind,
                    table: ROUTE_SEED_SET,
                    column: kind.route_column(),
                    name: name.to_owned(),
                });
            }
        }
        Ok(())
    }

    /// Fetches one route by `agent_type`; miss = `Ok(None)`.
    ///
    /// A miss is NOT a fallback: DL-188 rules the declaration fail-loud, so the
    /// caller decides, and no default route is substituted here.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn routes_get(
        &self,
        agent_type: &str,
    ) -> Result<Option<AgentRouteRow>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {ROUTE_COLUMNS} FROM agent_routes WHERE agent_type = ?1"),
                [Value::Text(agent_type.to_string())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(Some(row_to_route(&row)?)),
            None => Ok(None),
        }
    }

    /// Retires a route by key; `true` when a row went, `false` when none
    /// existed.
    ///
    /// This is the remedy [`SettingsError::ProfileInUse`] asks the caller to
    /// perform: without it a profile with a route is undeletable except by
    /// re-pointing the route at another existing profile.
    ///
    /// The key is screened by the SAME [`check_route_key`] the write door
    /// applies, so a key that could never have been written cannot be presented
    /// here as a miss — a padded key silently answering `Ok(false)` would read
    /// as "already retired" for a route that is still live under its trimmed
    /// name. ONE statement, so the lock retry replays it whole.
    ///
    /// # Errors
    /// [`SettingsError::InvalidRouteKey`] when `agent_type` is not a usable
    /// lookup key; driver failures.
    pub async fn routes_delete(&self, agent_type: &str) -> Result<bool, SettingsError> {
        check_route_key(agent_type)?;
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM agent_routes WHERE agent_type = ?1 RETURNING agent_type",
                    [Value::Text(agent_type.to_string())],
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Seeds the shipped harness profiles, then the shipped routes, both under the dpkg
    /// conffile rule: a key never seeded lands; an unedited seeded row moves to a changed
    /// shipped declaration; a row the user edited is kept and named in
    /// [`ShippedSeedReport::edited_kept`]; a seeded key the user deleted stays deleted. Keys in
    /// the report are prefixed `harness_profiles/` or `agent_routes/`.
    ///
    /// # Errors
    /// A malformed shipped seed ([`SettingsError::Json`]), a seeded route failing the same key and
    /// env-NAME screens as [`SettingsDb::routes_set`], timestamp, or driver failures.
    pub async fn seed_default_agent_routes(&self) -> Result<ShippedSeedReport, SettingsError> {
        let mut report = ShippedSeedReport::default();
        report.absorb(
            "harness_profiles",
            self.seed_default_harness_profiles().await?,
        );
        let shipped = shipped_agent_routes()?;
        let now = util::now_rfc3339()?;
        let routes = seed_read_first(self.conn(), move |s| {
            let mut routes = ShippedSeedReport::default();
            for route in &shipped {
                let shipped_hash = canonical_hash(&route_declared_json(route))?;
                let current = current_route_hash(s.tx(), &route.agent_type)?;
                let verdict = conffile_verdict(
                    s,
                    ROUTE_SEED_SET,
                    &route.agent_type,
                    &shipped_hash,
                    &[],
                    current.as_deref(),
                    &now,
                )?;
                if matches!(verdict, Conffile::Insert | Conffile::Replace) {
                    s.write()?
                        .run(ROUTE_UPSERT_SQL, route_params(route, &now)?)
                        .seal()?;
                }
                routes.note(route.agent_type.clone(), verdict);
            }
            Ok(routes)
        })
        .await?;
        report.absorb(ROUTE_SEED_SET, routes);
        Ok(report)
    }

    /// Every shipped route whose stored row is not this release's declaration. A route the user
    /// retired is not listed: retiring it was their choice.
    pub(crate) async fn routes_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let mut out = Vec::new();
        for route in shipped_agent_routes()? {
            let shipped = route_declared_json(&route);
            let yours = match self.routes_get(&route.agent_type).await {
                Ok(Some(stored)) => route_declared_json(&stored),
                Ok(None) => continue,
                Err(e @ (SettingsError::CorruptRow(_) | SettingsError::Json(_))) => unreadable(&e),
                Err(e) => return Err(e),
            };
            if canonical_hash(&yours)? != canonical_hash(&shipped)? {
                out.push(ShippedDifference::new(
                    ROUTE_SEED_SET,
                    &route.agent_type,
                    yours,
                    shipped,
                ));
            }
        }
        Ok(out)
    }

    /// Writes this release's route `agent_type` over the stored row, bringing back one the user
    /// retired, and records it as shipped so the next release moves it again.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] when no shipped route has this key; a backend refusal when
    /// the profile it names was deleted; seed, timestamp or driver failures.
    pub async fn routes_reset_to_shipped(&self, agent_type: &str) -> Result<(), SettingsError> {
        let route = shipped_agent_routes()?
            .into_iter()
            .find(|r| r.agent_type == agent_type)
            .ok_or_else(|| SettingsError::NotShipped {
                id: shipped_row_id(ROUTE_SEED_SET, agent_type),
            })?;
        let hash = canonical_hash(&route_declared_json(&route))?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                tx.run(ROUTE_UPSERT_SQL, route_params(&route, &now)?)
                    .seal()?;
                record_shipped(&tx, ROUTE_SEED_SET, &route.agent_type, &hash, &now)?;
                commit_migration_tx(tx)
            })
            .await
    }

    /// Lists routes ordered by `agent_type`, drained, or truncated and reported.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn routes_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<AgentRouteRow>, SettingsError> {
        util::list_drained(
            self.conn(),
            &format!("SELECT {ROUTE_COLUMNS} FROM agent_routes ORDER BY agent_type"),
            limit,
            row_to_route,
        )
        .await
    }
}

/// Refuses an `agent_type` that cannot serve as a lookup key.
///
/// RULE: refused when it is empty or is not identical to its [`str::trim`]ed
/// form. Nothing narrower is enforced — the interior of the key is the user's
/// DECLARATION and a compiled vocabulary is what the hardcode-nothing rule forbids — and
/// `routes_set_refuses_a_blank_or_padded_agent_type` is the lock on both halves.
fn check_route_key(agent_type: &str) -> Result<(), SettingsError> {
    if agent_type.is_empty() {
        return Err(SettingsError::InvalidRouteKey { reason: "empty" });
    }
    if agent_type != agent_type.trim() {
        return Err(SettingsError::InvalidRouteKey {
            reason: "leading or trailing whitespace",
        });
    }
    Ok(())
}

/// The profile a route names, or the refusal of a route that names none. The
/// schema can hold a route without a profile; no write accepts one yet.
fn route_profile<'a>(
    agent_type: &str,
    profile_name: Option<&'a str>,
) -> Result<&'a str, SettingsError> {
    profile_name.ok_or_else(|| SettingsError::RouteNeedsProfile {
        agent_type: agent_type.to_owned(),
    })
}

/// Refuses a declared turn limit. Only a route without a profile takes one,
/// and no write accepts such a route yet.
fn check_route_max_turns(agent_type: &str, max_turns: Option<u32>) -> Result<(), SettingsError> {
    if max_turns.is_some() {
        return Err(SettingsError::RouteMaxTurnsNotAccepted {
            agent_type: agent_type.to_owned(),
        });
    }
    Ok(())
}

/// Refuses a declared effort that is empty or holds whitespace. Nothing narrower: which levels
/// exist is the harness's vocabulary, never a compiled list.
fn check_route_effort(effort: Option<&str>) -> Result<(), SettingsError> {
    match effort {
        Some("") => Err(SettingsError::InvalidRouteEffort { reason: "empty" }),
        Some(level) if level.chars().any(char::is_whitespace) => {
            Err(SettingsError::InvalidRouteEffort {
                reason: "holds whitespace",
            })
        }
        _ => Ok(()),
    }
}

/// Refuses an `upstream_env_names` element that is not a canonical variable
/// NAME, through the SAME [`EnvVarName::parse`] the config cascade resolves a
/// declared key through — one definition, so this persistence door and the
/// resolution door cannot decide the same input differently. Runs ahead of
/// serialization, so a refused declaration writes nothing.
///
/// The rejected element is never rendered: it may BE the pasted VALUE the
/// screen exists to catch. The COLUMN name is what reaches the validator as its
/// declaration site, so the refusal chain names the column and the rule and
/// carries no caller string at all.
///
/// RESIDUAL: a SHORT name-shaped secret still passes, exactly as it does on
/// `harness_profiles.api_key_env_var` — nothing here reads the environment, so
/// a terse uppercase token is indistinguishable from a variable name.
fn reject_non_name_env_names(names: &[String]) -> Result<(), SettingsError> {
    for (position, declared) in names.iter().enumerate() {
        if let Err(source) = EnvVarName::parse(ENV_NAMES_COLUMN, declared.clone()) {
            return Err(SettingsError::InvalidRouteEnvName {
                column: ENV_NAMES_COLUMN,
                position,
                source: Box::new(source),
            });
        }
    }
    Ok(())
}

/// The screened column, single-sourced so the refusal and the validator's
/// declaration-site label cannot drift from the column they describe.
const ENV_NAMES_COLUMN: &str = "upstream_env_names";

/// The `SELECT` column list — 12 names, positions `0..=11`, EXACTLY the order
/// [`row_to_route`] indexes. Index contract: a name moved/added/removed here
/// silently misassigns every later field, so `route_columns_index_contract`
/// locks the order against a real row's `column_name`.
const ROUTE_COLUMNS: &str = "agent_type, kind, profile_name, model, base_policy_ref, \
     upstream_command, upstream_args, upstream_env_names, updated_at, deny_set_ref, effort, \
     max_turns";

/// [`ROUTE_COLUMNS`] as a table before [`crate::migrate::ROUTE_MAX_TURNS_STEP`]
/// can answer it: no `max_turns` column yet, so the position reads NULL, the
/// value every such route has.
const ROUTE_COLUMNS_BEFORE_MAX_TURNS: &str = "agent_type, kind, profile_name, model, \
     base_policy_ref, upstream_command, upstream_args, upstream_env_names, updated_at, \
     deny_set_ref, effort, NULL";

/// One atomic statement, so the lock retry replays it whole without partial work.
const ROUTE_UPSERT_SQL: &str = "INSERT INTO agent_routes (
        agent_type, kind, profile_name, model, base_policy_ref,
        upstream_command, upstream_args, upstream_env_names, updated_at,
        deny_set_ref, effort, max_turns
     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
     ON CONFLICT(agent_type) DO UPDATE SET
        kind = excluded.kind, profile_name = excluded.profile_name,
        model = excluded.model, base_policy_ref = excluded.base_policy_ref,
        upstream_command = excluded.upstream_command,
        upstream_args = excluded.upstream_args,
        upstream_env_names = excluded.upstream_env_names,
        updated_at = excluded.updated_at,
        deny_set_ref = excluded.deny_set_ref,
        effort = excluded.effort,
        max_turns = excluded.max_turns";

pub(crate) const ROUTE_SEED_SET: &str = "agent_routes";

/// The shipped routes as rows, screened by the same key and env-NAME rules as
/// [`SettingsDb::routes_set`], for a reader that needs the declaration without a database.
///
/// # Errors
/// A malformed shipped seed, or a shipped route failing a screen.
pub fn shipped_agent_routes() -> Result<Vec<AgentRouteRow>, SettingsError> {
    let seeds: Vec<SeedRoute> = serde_json::from_str(SEED_AGENT_ROUTES)?;
    seeds
        .into_iter()
        .map(|s| {
            route_profile(&s.agent_type, s.profile_name.as_deref())?;
            check_route_max_turns(&s.agent_type, s.max_turns)?;
            check_route_key(&s.agent_type)?;
            reject_non_name_env_names(&s.upstream_env_names)?;
            check_route_effort(s.effort.as_deref())?;
            Ok(AgentRouteRow {
                agent_type: s.agent_type,
                kind: s.kind,
                profile_name: s.profile_name,
                model: s.model,
                base_policy_ref: s.base_policy_ref,
                upstream_command: s.upstream_command,
                upstream_args: s.upstream_args,
                upstream_env_names: s.upstream_env_names,
                updated_at: OffsetDateTime::UNIX_EPOCH,
                deny_set_ref: Some(s.deny_set_ref),
                effort: s.effort,
                max_turns: s.max_turns,
            })
        })
        .collect()
}

/// [`ROUTE_UPSERT_SQL`]'s bound parameters for `route`, stamped `now`.
fn route_params(route: &AgentRouteRow, now: &str) -> Result<Vec<Value>, SettingsError> {
    Ok(vec![
        Value::Text(route.agent_type.clone()),
        Value::Text(route.kind.clone()),
        match &route.profile_name {
            Some(declared) => Value::Text(declared.clone()),
            None => Value::Null,
        },
        Value::Text(route.model.clone()),
        Value::Text(route.base_policy_ref.clone()),
        Value::Text(route.upstream_command.clone()),
        Value::Text(serde_json::to_string(&route.upstream_args)?),
        Value::Text(serde_json::to_string(&route.upstream_env_names)?),
        Value::Text(now.to_owned()),
        // NULL, never "": the column is how ABSENCE stays expressible.
        match &route.deny_set_ref {
            Some(declared) => Value::Text(declared.clone()),
            None => Value::Null,
        },
        match &route.effort {
            Some(declared) => Value::Text(declared.clone()),
            None => Value::Null,
        },
        match route.max_turns {
            Some(limit) => Value::Integer(i64::from(limit)),
            None => Value::Null,
        },
    ])
}

/// The declared columns the conffile hash covers: everything but the key and the timestamp.
///
/// `effort` and `max_turns` join only when declared, so a row that declares neither hashes as it
/// did before the column existed and an unedited shipped route is not mistaken for an edited one.
/// A named profile renders as the bare name, as it did when every route had one.
fn route_declared_json(r: &AgentRouteRow) -> Json {
    let mut declared = serde_json::json!({
        "kind": r.kind,
        "profile_name": r.profile_name,
        "model": r.model,
        "base_policy_ref": r.base_policy_ref,
        "upstream_command": r.upstream_command,
        "upstream_args": r.upstream_args,
        "upstream_env_names": r.upstream_env_names,
        "deny_set_ref": r.deny_set_ref,
    });
    if let Some(effort) = &r.effort {
        declared["effort"] = Json::String(effort.clone());
    }
    if let Some(limit) = r.max_turns {
        declared["max_turns"] = Json::from(limit);
    }
    declared
}

/// The conffile hash of the stored route keyed `agent_type`, if one exists.
pub(crate) fn current_route_hash(
    tx: &Transaction,
    agent_type: &str,
) -> Result<Option<String>, SettingsError> {
    route_hash_over(tx, ROUTE_COLUMNS, agent_type)
}

/// [`current_route_hash`] for a migration step that runs before
/// [`crate::migrate::ROUTE_MAX_TURNS_STEP`], on a table without `max_turns`.
/// The hash is the same: an absent turn limit does not join it.
pub(crate) fn route_hash_before_max_turns(
    tx: &Transaction,
    agent_type: &str,
) -> Result<Option<String>, SettingsError> {
    route_hash_over(tx, ROUTE_COLUMNS_BEFORE_MAX_TURNS, agent_type)
}

/// The conffile hash of the route keyed `agent_type`, read over `columns`,
/// which must hold [`row_to_route`]'s positions.
fn route_hash_over(
    tx: &Transaction,
    columns: &str,
    agent_type: &str,
) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            &format!("SELECT {columns} FROM agent_routes WHERE agent_type = ?1"),
            [Value::Text(agent_type.to_string())],
        )
        .seal()?;
    let Some(row) = rows.next() else {
        return Ok(None);
    };
    Ok(Some(canonical_hash(&route_declared_json(&row_to_route(
        &row,
    )?))?))
}

/// Reconstructs an [`AgentRouteRow`] from a [`ROUTE_COLUMNS`]-shaped row.
fn row_to_route(row: &Row) -> Result<AgentRouteRow, SettingsError> {
    let agent_type: String = row.get(0).seal()?;
    let kind: String = row.get(1).seal()?;
    let profile_name: Option<String> = row.get(2).seal()?;
    let model: String = row.get(3).seal()?;
    let base_policy_ref: String = row.get(4).seal()?;
    let upstream_command: String = row.get(5).seal()?;
    let upstream_args: String = row.get(6).seal()?;
    let upstream_env_names: String = row.get(7).seal()?;
    let updated_at: String = row.get(8).seal()?;
    // NULL stays None: a coalesce here would report a declaration nobody made.
    let deny_set_ref: Option<String> = row.get(9).seal()?;
    let effort: Option<String> = row.get(10).seal()?;
    let max_turns: Option<i64> = row.get(11).seal()?;
    let max_turns = max_turns
        .map(|limit| {
            u32::try_from(limit).map_err(|_| {
                SettingsError::CorruptRow(format!(
                    "agent_routes.max_turns is out of range for route {agent_type:?}"
                ))
            })
        })
        .transpose()?;

    Ok(AgentRouteRow {
        deny_set_ref,
        effort,
        max_turns,
        upstream_args: decode_string_array(&upstream_args, "upstream_args", &agent_type)?,
        upstream_env_names: decode_string_array(
            &upstream_env_names,
            "upstream_env_names",
            &agent_type,
        )?,
        agent_type,
        kind,
        profile_name,
        model,
        base_policy_ref,
        upstream_command,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

/// Decodes a stored JSON string array, naming only `column` and `agent_type` on
/// failure.
///
/// A TYPED decode (`from_str::<Vec<String>>`) embeds the offending stored VALUE
/// in its serde message, so stored content would render into an error or log —
/// the same hazard `harness_profiles.argv` decodes untyped to avoid. Decode
/// untyped, then filter.
fn decode_string_array(
    raw: &str,
    column: &str,
    agent_type: &str,
) -> Result<Vec<String>, SettingsError> {
    let Ok(Json::Array(items)) = serde_json::from_str::<Json>(raw) else {
        return Err(SettingsError::CorruptRow(format!(
            "agent_routes.{column} is not a JSON array for route {agent_type:?}"
        )));
    };
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let Json::String(s) = item else {
            return Err(SettingsError::CorruptRow(format!(
                "agent_routes.{column} holds a non-string element for route {agent_type:?}"
            )));
        };
        out.push(s);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `profile_name` is a live foreign key on this driver, so a route needs a
    /// real `harness_profiles` referent before it can be written at all.
    async fn open_seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_harness_profiles()
            .await
            .expect("seed referents");
        db
    }

    /// An install the previous build seeded — shipped route with asset-file refs and the hash of
    /// that body recorded, the retired `lagom` row, schema 38 — migrates to names: the shipped
    /// relative refs become names, any other path stays as written for lowering to refuse naming
    /// it, the `lagom` row goes, and the unedited shipped route then reads as CURRENT rather than
    /// as a user edit.
    #[tokio::test]
    async fn an_install_seeded_with_asset_paths_migrates_to_names_and_reads_as_current() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.seed_default_agent_routes().await.expect("seed");
        let mut old = db
            .routes_get("enrichment")
            .await
            .expect("get")
            .expect("ships");
        old.base_policy_ref = "summary.toml".to_owned();
        old.deny_set_ref = Some("deny/claude-summary.toml".to_owned());
        let old_hash = canonical_hash(&route_declared_json(&old)).expect("hash");
        let conn = db.conn();
        conn.execute(
            "UPDATE agent_routes SET base_policy_ref = ?1, deny_set_ref = ?2 \
             WHERE agent_type = 'enrichment'",
            ["summary.toml", "deny/claude-summary.toml"],
        )
        .await
        .expect("the previous build's refs");
        conn.execute(
            "UPDATE shipped_seed_rows SET seeded_hash = ?1 \
             WHERE seed_set = 'agent_routes' AND seed_key = 'enrichment'",
            [old_hash.as_str()],
        )
        .await
        .expect("the previous build's record");
        for (agent_type, base, deny) in [
            (
                "relative",
                "researcher.toml",
                Some("deny/codex-default.toml"),
            ),
            (
                "by-repo-path",
                "packaging/lagom/researcher.toml",
                Some("packaging/lagom/deny/codex-default.toml"),
            ),
            ("custom-file", "/abs/mine.toml", None),
            (
                "own-copy",
                "/abs/summary.toml",
                Some("/abs/deny/claude-summary.toml"),
            ),
        ] {
            conn.execute(
                "INSERT INTO agent_routes (agent_type, kind, profile_name, model, base_policy_ref, \
                 upstream_command, upstream_args, upstream_env_names, updated_at, deny_set_ref) \
                 VALUES (?1, 'claude', 'claude', 'sonnet', ?2, 'hylla', '[]', '[]', \
                 '2020-01-01T00:00:00Z', ?3)",
                (agent_type, base, deny),
            )
            .await
            .expect("a user's own route");
        }
        db.setting_set("lagom", &serde_json::json!({"policy_root": "/some/dir"}))
            .await
            .expect("the retired row");
        conn.execute_batch("PRAGMA user_version = 38")
            .await
            .expect("the previous schema");
        drop(db);

        let db = SettingsDb::open(&path).await.expect("migrate");
        let refs = async |agent_type: &str| {
            let row = db
                .routes_get(agent_type)
                .await
                .expect("get")
                .expect("present");
            (row.base_policy_ref, row.deny_set_ref)
        };
        assert_eq!(
            refs("enrichment").await,
            ("summary".to_owned(), Some("claude-summary".to_owned()))
        );
        assert_eq!(
            refs("relative").await,
            ("researcher".to_owned(), Some("codex-default".to_owned()))
        );
        assert_eq!(
            refs("by-repo-path").await,
            (
                "packaging/lagom/researcher.toml".to_owned(),
                Some("packaging/lagom/deny/codex-default.toml".to_owned())
            )
        );
        assert_eq!(
            refs("custom-file").await,
            ("/abs/mine.toml".to_owned(), None)
        );
        assert_eq!(
            refs("own-copy").await,
            (
                "/abs/summary.toml".to_owned(),
                Some("/abs/deny/claude-summary.toml".to_owned())
            )
        );
        assert!(db.setting_get("lagom").await.expect("get").is_none());

        let report = db.seed_default_agent_routes().await.expect("reseed");
        assert!(
            report.edited_kept.is_empty() && report.updated.is_empty(),
            "the migrated shipped route must read as current: {report:?}"
        );
    }

    /// Schema 38 holding `old` as the enrichment route, seeded with `recorded` as its body.
    async fn install_at_38(old: &AgentRouteRow, recorded: &AgentRouteRow) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open_before_command_step(&path)
            .await
            .expect("open");
        db.seed_default_agent_routes().await.expect("seed");
        let conn = db.conn();
        conn.execute(
            "UPDATE agent_routes SET model = ?1, base_policy_ref = ?2, deny_set_ref = ?3, \
             effort = ?4 WHERE agent_type = 'enrichment'",
            (
                old.model.as_str(),
                old.base_policy_ref.as_str(),
                old.deny_set_ref.as_deref(),
                old.effort.as_deref(),
            ),
        )
        .await
        .expect("the earlier release's body");
        let hash = canonical_hash(&route_declared_json(recorded)).expect("hash");
        conn.execute(
            "UPDATE shipped_seed_rows SET seeded_hash = ?1 \
             WHERE seed_set = 'agent_routes' AND seed_key = 'enrichment'",
            [hash.as_str()],
        )
        .await
        .expect("the earlier release's record");
        conn.execute_batch("PRAGMA user_version = 38")
            .await
            .expect("the previous schema");
        dir
    }

    /// Earlier shipped enrichment bodies, each with the relative refs its release shipped.
    fn earlier_shipped_bodies(current: &AgentRouteRow) -> Vec<AgentRouteRow> {
        let mut no_effort = current.clone();
        no_effort.base_policy_ref = "summary.toml".to_owned();
        no_effort.deny_set_ref = Some("deny/claude-summary.toml".to_owned());
        no_effort.effort = None;
        let mut enrichment_ceiling = no_effort.clone();
        enrichment_ceiling.base_policy_ref = "enrichment.toml".to_owned();
        enrichment_ceiling.deny_set_ref = Some("deny/claude-default.toml".to_owned());
        vec![no_effort, enrichment_ceiling]
    }

    /// An unedited route an EARLIER release seeded — a body that differs from today's shipped
    /// route in more than its refs — still moves to the shipped body after the rename, reported
    /// as UPDATED. The rename alone would strand it as a user edit.
    #[tokio::test]
    async fn an_unedited_route_from_an_earlier_release_is_updated_after_the_rename() {
        let current = shipped_agent_routes()
            .expect("shipped")
            .into_iter()
            .find(|r| r.agent_type == "enrichment")
            .expect("enrichment ships");
        for old in earlier_shipped_bodies(&current) {
            let dir = install_at_38(&old, &old).await;
            let path =
                camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
            let db = SettingsDb::open(&path).await.expect("migrate");
            let report = db.seed_default_agent_routes().await.expect("reseed");
            assert_eq!(
                report.updated,
                vec!["agent_routes/enrichment".to_owned()],
                "{}: {report:?}",
                old.base_policy_ref
            );
            assert!(report.edited_kept.is_empty(), "{report:?}");
            let mut got = db
                .routes_get("enrichment")
                .await
                .expect("get")
                .expect("present");
            got.updated_at = current.updated_at;
            assert_eq!(got, current, "{}", old.base_policy_ref);
        }
    }

    /// Control: a route the user edited before the rename is still kept as an edit after it,
    /// with its refs renamed and the edit intact.
    #[tokio::test]
    async fn a_route_edited_before_the_rename_stays_an_edit() {
        let current = shipped_agent_routes()
            .expect("shipped")
            .into_iter()
            .find(|r| r.agent_type == "enrichment")
            .expect("enrichment ships");
        let seeded = earlier_shipped_bodies(&current).remove(0);
        let mut edited = seeded.clone();
        edited.model = "user-chosen-model".to_owned();
        let dir = install_at_38(&edited, &seeded).await;
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("migrate");
        let report = db.seed_default_agent_routes().await.expect("reseed");
        assert_eq!(
            report.edited_kept,
            vec!["agent_routes/enrichment".to_owned()],
            "{report:?}"
        );
        assert!(report.updated.is_empty(), "{report:?}");
        let got = db
            .routes_get("enrichment")
            .await
            .expect("get")
            .expect("kept");
        assert_eq!(got.model, "user-chosen-model");
        assert_eq!(
            (got.base_policy_ref.as_str(), got.deny_set_ref.as_deref()),
            ("summary", Some("claude-summary"))
        );
    }

    /// A misspelled key in a shipped route refuses the seed rather than being
    /// dropped. The control is the shipped file itself, so the refusal can only
    /// come from the added key.
    #[test]
    fn seed_route_refuses_an_unknown_key() {
        serde_json::from_str::<Vec<SeedRoute>>(SEED_AGENT_ROUTES).expect("control parses");
        let mut doc: serde_json::Value = serde_json::from_str(SEED_AGENT_ROUTES).expect("json");
        doc[0]["upstream_env_nmaes"] = serde_json::Value::Array(Vec::new());
        let err = serde_json::from_value::<Vec<SeedRoute>>(doc)
            .err()
            .expect("a misspelled key must refuse");
        assert!(err.to_string().contains("upstream_env_nmaes"), "{err}");
    }

    /// Every link of an error chain rendered four ways, walked to exhaustion,
    /// with the link count.
    ///
    /// A check that reads only the top link is blind to a value carried in a
    /// `source()`, and `source()` is exactly where a wrapped validator error
    /// would put one — a nested source rendering the guarded value has already
    /// passed a non-walking guard elsewhere in this tree.
    fn rendered_chain(err: &dyn std::error::Error) -> (String, usize) {
        let mut rendered = String::new();
        let mut link = Some(err);
        let mut depth = 0usize;
        while let Some(current) = link {
            // A cyclic chain must fail loud, never spin.
            assert!(depth < 64, "error chain exceeded 64 links: {rendered}");
            rendered.push_str(&format!("{current}|{current:#}|{current:?}|{current:#?}|"));
            link = current.source();
            depth += 1;
        }
        (rendered, depth)
    }

    /// A route whose every column carries a distinct value, so a read-back that
    /// crossed two fields is visible rather than masked by shared content.
    fn sample(agent_type: &str) -> AgentRouteRow {
        AgentRouteRow {
            agent_type: agent_type.to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: Some("claude".to_owned()),
            model: "opus".to_owned(),
            base_policy_ref: "researcher".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["-p".to_owned(), "--json".to_owned()],
            // Synthetic NAME; no real credential appears here.
            upstream_env_names: vec!["SYNTHETIC_TOKEN_NAME".to_owned()],
            updated_at: OffsetDateTime::UNIX_EPOCH,
            deny_set_ref: Some("claude-default".to_owned()),
            effort: Some("medium".to_owned()),
            max_turns: None,
        }
    }

    /// A declared effort survives the round trip, an undeclared one reads back ABSENT, and
    /// declaring none leaves the conffile hash as it was before the column existed.
    #[tokio::test]
    async fn effort_round_trips_and_absent_stays_absent() {
        let db = open_seeded().await;
        db.routes_set(&sample("enricher")).await.expect("declared");
        let mut absent = sample("auditor");
        absent.effort = None;
        db.routes_set(&absent).await.expect("absent");
        let read = async |key: &str| db.routes_get(key).await.expect("get").expect("row").effort;
        assert_eq!(read("enricher").await.as_deref(), Some("medium"));
        assert_eq!(read("auditor").await, None);
        assert!(
            route_declared_json(&absent).get("effort").is_none(),
            "an undeclared effort must not move the conffile hash"
        );
    }

    /// A blank or whitespace effort is refused at the write door, typed and as caller input, and
    /// writes nothing; a well-formed level in the same slot lands.
    #[tokio::test]
    async fn routes_set_refuses_a_blank_or_whitespace_effort() {
        let db = open_seeded().await;
        for (bad, reason) in [
            ("", "empty"),
            (" ", "holds whitespace"),
            ("lo w", "holds whitespace"),
            ("low\t", "holds whitespace"),
        ] {
            let mut route = sample("enricher");
            route.effort = Some(bad.to_owned());
            let err = db.routes_set(&route).await.expect_err("must refuse");
            assert!(
                matches!(&err, SettingsError::InvalidRouteEffort { reason: r } if *r == reason),
                "{bad:?}: {err:?}"
            );
            assert!(err.is_declaration_refusal(), "{err:?}");
            assert_eq!(
                db.routes_get("enricher").await.expect("get"),
                None,
                "{bad:?}"
            );
        }
        db.routes_set(&sample("enricher")).await.expect("control");
    }

    /// Every shipped route declares a well-formed effort or none.
    #[test]
    fn shipped_routes_carry_a_usable_effort() {
        let shipped = shipped_agent_routes().expect("shipped routes parse");
        let enrichment = shipped
            .iter()
            .find(|r| r.agent_type == "enrichment")
            .expect("the enrichment route ships");
        assert_eq!(enrichment.effort.as_deref(), Some("low"));
    }

    /// A written route reads back column-for-column, and `updated_at` is the
    /// repo's stamp rather than the caller's — the write door owns the clock, so
    /// a caller cannot backdate a declaration.
    #[tokio::test]
    async fn routes_set_then_get_round_trips_every_column() {
        let db = open_seeded().await;
        let declared = sample("enricher");
        db.routes_set(&declared).await.expect("set");

        let read = db
            .routes_get("enricher")
            .await
            .expect("get")
            .expect("route present");

        assert_eq!(read.agent_type, declared.agent_type);
        assert_eq!(read.kind, declared.kind);
        assert_eq!(read.profile_name, declared.profile_name);
        assert_eq!(read.model, declared.model);
        assert_eq!(read.base_policy_ref, declared.base_policy_ref);
        assert_eq!(read.upstream_command, declared.upstream_command);
        assert_eq!(read.upstream_args, declared.upstream_args);
        assert_eq!(read.upstream_env_names, declared.upstream_env_names);
        assert_eq!(read.deny_set_ref, declared.deny_set_ref);
        assert_eq!(read.effort, declared.effort);
        assert!(read.updated_at > declared.updated_at, "repo must stamp now");
    }

    /// THE ORACLE. A DECLARED deny-set reference survives the round trip, an
    /// UNDECLARED one reads back ABSENT, and a reference naming no deny set —
    /// the empty name included — is refused rather than stored, so a miss can
    /// never read back as a tool policy nobody declared.
    ///
    /// COVERAGE LIMIT: persistence round-trip fidelity only. It says nothing
    /// about whether any spawn path honours the reference.
    #[tokio::test]
    async fn deny_set_reference_round_trips_and_absent_stays_distinct_from_empty() {
        let db = open_seeded().await;
        let read = async |key: &str| {
            db.routes_get(key)
                .await
                .expect("get")
                .expect("route present")
                .deny_set_ref
        };
        db.deny_set_set("enricher", r#"{"deny":["Bash"]}"#)
            .await
            .expect("declare a custom deny set");

        let mut declared = sample("enricher");
        declared.deny_set_ref = Some("enricher".to_owned());
        db.routes_set(&declared).await.expect("declared");

        let mut absent = sample("auditor");
        absent.deny_set_ref = None;
        db.routes_set(&absent).await.expect("absent");

        let mut empty = sample("judge");
        empty.deny_set_ref = Some(String::new());
        assert!(
            matches!(
                db.routes_set(&empty).await,
                Err(SettingsError::UnknownLagomAsset { .. })
            ),
            "the empty name declares no deny set"
        );

        assert_eq!(
            read("enricher").await.as_deref(),
            Some("enricher"),
            "a declared reference must survive verbatim"
        );
        assert_eq!(
            read("auditor").await,
            None,
            "an undeclared reference reads ABSENT"
        );
        assert_eq!(
            db.routes_get("judge").await.expect("get"),
            None,
            "a refused route writes nothing"
        );
    }

    /// GUARD. The reference is stored AS DECLARED — a path separator, an
    /// interior space and a DECOMPOSED non-ASCII character all survive
    /// byte-identical, so an NFC pass or any other normalization would show
    /// here. This column sits on the `upstream_args` side of the screening
    /// boundary, never the env-NAME side.
    #[tokio::test]
    async fn deny_set_reference_is_never_normalized() {
        let db = open_seeded().await;
        // u + COMBINING DIAERESIS: NFC would fuse it to a single scalar.
        let declared = "deny sets/u\u{308}nicode ref";
        db.deny_set_set(declared, r#"{"deny":[]}"#)
            .await
            .expect("declare the oddly named set");
        let mut route = sample("enricher");
        route.deny_set_ref = Some(declared.to_owned());
        db.routes_set(&route).await.expect("set");

        let read = db
            .routes_get("enricher")
            .await
            .expect("get")
            .expect("route present")
            .deny_set_ref
            .expect("declared");
        assert_eq!(
            read.as_bytes(),
            declared.as_bytes(),
            "the declared reference was rewritten: {read:?}"
        );
    }

    /// A route naming a `harness_profiles` row that does not exist is refused,
    /// and a seeded referent then persists — so the refusal is the missing row
    /// and not a blanket rejection.
    ///
    /// REGRESSION LOCK, NOT AN ORACLE. It rests on foreign-key enforcement
    /// declared by `SettingsDb::open` (`migrate::enable_foreign_keys`), whose
    /// read-back is proved by
    /// `migrate::tests::enable_foreign_keys_refuses_when_the_pragma_cannot_take`.
    #[tokio::test]
    async fn routes_set_refuses_a_dangling_profile_name() {
        let unseeded = SettingsDb::open_in_memory().await.expect("open");
        let mut route = sample("enricher");
        route.profile_name = Some("no-such-profile".to_owned());
        unseeded
            .routes_set(&route)
            .await
            .expect_err("dangling profile_name must not persist");
        assert!(
            unseeded
                .routes_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "refused route must leave no row"
        );

        let seeded = open_seeded().await;
        seeded.routes_set(&sample("enricher")).await.expect("set");
        assert_eq!(
            seeded.routes_list(None).await.expect("list").items.len(),
            1,
            "a real referent persists"
        );
    }

    /// An undeclared profile is refused by the write door itself, typed and as
    /// caller input naming the profile, before the foreign key fires, and
    /// nothing is written. Every client gets this one refusal from here.
    #[tokio::test]
    async fn routes_set_names_an_undeclared_profile_and_writes_nothing() {
        let db = open_seeded().await;
        let mut route = sample("enricher");
        route.profile_name = Some("no-such-profile".to_owned());
        let err = db.routes_set(&route).await.expect_err("must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::UnknownRouteProfile { profile_name } if profile_name == "no-such-profile"
            ),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        assert_eq!(
            err.to_string(),
            "route names harness profile \"no-such-profile\", which is not declared"
        );
        assert_eq!(db.routes_get("enricher").await.expect("get"), None);

        db.routes_set(&sample("enricher")).await.expect("control");
    }

    /// A route that names no profile is refused by the write door, typed and
    /// as caller input, and nothing is written; the same route with its
    /// profile lands.
    #[tokio::test]
    async fn routes_set_refuses_a_route_without_a_profile_and_writes_nothing() {
        let db = open_seeded().await;
        let mut route = sample("enricher");
        route.profile_name = None;
        let err = db.routes_set(&route).await.expect_err("must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::RouteNeedsProfile { agent_type } if agent_type == "enricher"
            ),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        assert_eq!(db.routes_get("enricher").await.expect("get"), None);

        db.routes_set(&sample("enricher")).await.expect("control");
    }

    /// A declared turn limit is refused, and nothing is written. A route with
    /// a profile is refused for the limit; the shape the schema allows, a limit
    /// and no profile, is refused for the missing profile, which is checked
    /// first. The same route without the limit lands.
    #[tokio::test]
    async fn routes_set_refuses_a_turn_limit_and_writes_nothing() {
        let db = open_seeded().await;
        let mut with_profile = sample("enricher");
        with_profile.max_turns = Some(5);
        let err = db.routes_set(&with_profile).await.expect_err("must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::RouteMaxTurnsNotAccepted { agent_type } if agent_type == "enricher"
            ),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        assert_eq!(db.routes_get("enricher").await.expect("get"), None);

        let mut without_profile = sample("enricher");
        without_profile.profile_name = None;
        without_profile.effort = None;
        without_profile.deny_set_ref = None;
        without_profile.max_turns = Some(5);
        let err = db
            .routes_set(&without_profile)
            .await
            .expect_err("must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::RouteNeedsProfile { agent_type } if agent_type == "enricher"
            ),
            "{err:?}"
        );
        assert_eq!(db.routes_get("enricher").await.expect("get"), None);

        db.routes_set(&sample("enricher")).await.expect("control");
    }

    /// The conffile hash names a profile as the bare name and leaves out a
    /// turn limit nobody declared, so a stored route hashes as it did before
    /// the column existed; a declared limit moves the hash.
    #[test]
    fn route_declared_json_names_max_turns_only_when_declared() {
        let route = sample("enricher");
        let declared = route_declared_json(&route);
        assert_eq!(declared["profile_name"], Json::String("claude".to_owned()));
        assert!(declared.get("max_turns").is_none(), "{declared}");

        let mut limited = route.clone();
        limited.max_turns = Some(5);
        let declared_limit = route_declared_json(&limited);
        assert_eq!(declared_limit["max_turns"], Json::from(5_u32));
        assert_ne!(
            canonical_hash(&declared).expect("hash"),
            canonical_hash(&declared_limit).expect("hash")
        );
    }

    /// A fresh database gets the shipped enrichment route, over a shipped profile whose argv
    /// places the model — the pair a fresh install needs to spawn with the declared model.
    #[tokio::test]
    async fn seeding_ships_an_enrichment_route_whose_profile_places_the_model() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(db.routes_list(None).await.expect("list").items.is_empty());

        let report = db.seed_default_agent_routes().await.expect("seed");
        assert!(
            report
                .inserted
                .contains(&"agent_routes/enrichment".to_string()),
            "{report:?}"
        );

        let route = db
            .routes_get("enrichment")
            .await
            .expect("get")
            .expect("the enrichment route ships");
        assert!(
            !route.model.trim().is_empty(),
            "a shipped route names a model"
        );
        assert!(
            route.deny_set_ref.is_some(),
            "a shipped route declares its deny set"
        );
        let profile = db
            .harness_get(
                route
                    .profile_name
                    .as_deref()
                    .expect("a shipped route names a profile"),
            )
            .await
            .expect("get")
            .expect("the route's profile ships with it");
        assert!(
            profile
                .argv
                .iter()
                .any(|a| a.contains(crate::MODEL_PLACEHOLDER)),
            "the shipped profile must place the model: {:?}",
            profile.argv
        );
    }

    /// A user's edit to the shipped route survives a re-seed and is reported as kept, and a
    /// route the user deleted is never brought back.
    #[tokio::test]
    async fn reseeding_keeps_a_user_edit_and_never_restores_a_deleted_route() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_agent_routes().await.expect("seed");
        let mut edited = db
            .routes_get("enrichment")
            .await
            .expect("get")
            .expect("shipped");
        edited.model = "user-chosen-model".to_owned();
        db.routes_set(&edited).await.expect("edit");

        let report = db.seed_default_agent_routes().await.expect("re-seed");
        assert_eq!(
            report.edited_kept,
            vec!["agent_routes/enrichment".to_string()]
        );
        assert!(report.inserted.is_empty() && report.updated.is_empty());
        assert_eq!(
            db.routes_get("enrichment")
                .await
                .expect("get")
                .expect("kept")
                .model,
            "user-chosen-model"
        );

        assert!(db.routes_delete("enrichment").await.expect("delete"));
        assert_eq!(
            db.seed_default_agent_routes().await.expect("re-seed"),
            ShippedSeedReport::default()
        );
        assert_eq!(db.routes_get("enrichment").await.expect("get"), None);
    }

    /// A miss is `None`, never a substituted default route (DL-188 fail-loud).
    #[tokio::test]
    async fn routes_get_miss_is_none() {
        let db = open_seeded().await;
        assert_eq!(db.routes_get("absent").await.expect("get"), None);
    }

    /// A second write to the same key REPLACES rather than duplicating or
    /// erroring: `agent_type` is the declaration key.
    #[tokio::test]
    async fn routes_set_upserts_on_the_agent_type_key() {
        let db = open_seeded().await;
        db.routes_set(&sample("enricher")).await.expect("first");
        let mut second = sample("enricher");
        second.model = "sol".to_owned();
        db.routes_set(&second).await.expect("second");

        let listed = db.routes_list(None).await.expect("list");
        assert_eq!(listed.items.len(), 1, "upsert must not duplicate the key");
        assert_eq!(listed.items[0].model, "sol");
        assert!(!listed.truncated);
    }

    /// [`ROUTE_COLUMNS`] order is what [`row_to_route`] indexes, asserted
    /// against a REAL row's `column_name` rather than against the constant
    /// itself — a self-comparison could not detect a reordering.
    #[tokio::test]
    async fn route_columns_index_contract() {
        let db = open_seeded().await;
        db.routes_set(&sample("enricher")).await.expect("set");
        let mut rows = db
            .conn()
            .query(&format!("SELECT {ROUTE_COLUMNS} FROM agent_routes"), ())
            .await
            .expect("query");
        let row = rows.next().expect("row");
        for (i, expected) in [
            "agent_type",
            "kind",
            "profile_name",
            "model",
            "base_policy_ref",
            "upstream_command",
            "upstream_args",
            "upstream_env_names",
            "updated_at",
            "deny_set_ref",
            "effort",
            "max_turns",
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                row.column_name(i).expect("column name"),
                expected,
                "column {i} moved"
            );
        }
    }

    /// The pre-step list holds [`row_to_route`]'s positions: it is
    /// [`ROUTE_COLUMNS`] with only the turn limit read as NULL.
    #[test]
    fn route_columns_before_max_turns_keep_every_position() {
        assert_eq!(ROUTE_COLUMNS.matches("max_turns").count(), 1);
        assert_eq!(
            ROUTE_COLUMNS_BEFORE_MAX_TURNS,
            ROUTE_COLUMNS.replace("max_turns", "NULL")
        );
    }

    /// A blank or whitespace-padded `agent_type` is not a usable lookup key, so
    /// `routes_set` refuses every such form with the typed variant and leaves
    /// the table empty; the positive control writes the trimmed name straight
    /// afterwards, so a refusal coming from a broken write door rather than from
    /// the rule would show here.
    #[tokio::test]
    async fn routes_set_refuses_a_blank_or_padded_agent_type() {
        let db = open_seeded().await;
        for key in ["", " ", "\t", "\u{a0}", " enricher", "enricher\n"] {
            let err = db.routes_set(&sample(key)).await.expect_err("must refuse");
            assert!(
                matches!(err, SettingsError::InvalidRouteKey { .. }),
                "wrong variant for {key:?}: {err:?}"
            );
        }
        assert!(
            db.routes_list(None).await.expect("list").items.is_empty(),
            "a refused key must leave no row"
        );

        db.routes_set(&sample("enricher")).await.expect("control");
        let listed = db.routes_list(None).await.expect("list");
        assert_eq!(listed.items.len(), 1, "control must round-trip");
        assert_eq!(listed.items[0].agent_type, "enricher");
    }

    /// An `upstream_env_names` element that is not a variable NAME is refused
    /// before any statement executes, the table stays empty, and the refusal
    /// renders the POSITION and the COLUMN and no declared string — through
    /// every formatter a caller reaches, including the `source()` chain, since
    /// the rejected element may BE the pasted secret. The control writes a route
    /// whose every element parses, so the refusal is the rule and not a broken
    /// write door.
    #[tokio::test]
    async fn routes_set_refuses_an_env_name_that_is_not_a_variable_name() {
        let db = open_seeded().await;
        // Synthetic paste, credential-SHAPED and credential-free: one
        // undifferentiated run over MAX_SEGMENT_LEN.
        let pasted = "SK7QP2ZM9X4TVB8CNH3GLW6RYD1EJF5AU0KOI2PS9TXQ4MZV7BND8CGH3RLW6YEJ1F5A";
        let mut route = sample("enricher");
        route.upstream_env_names = vec!["SYNTHETIC_TOKEN_NAME".to_owned(), pasted.to_owned()];

        let err = db.routes_set(&route).await.expect_err("must refuse");
        assert!(
            matches!(
                err,
                SettingsError::InvalidRouteEnvName {
                    column: "upstream_env_names",
                    position: 1,
                    ..
                }
            ),
            "refusal must name the column and the offending position: {err:?}"
        );
        let (renderings, depth) = rendered_chain(&err);
        assert!(
            depth >= 2,
            "the source chain must survive boxing, else the walk proves only the top link: {renderings}"
        );
        assert!(
            !renderings.contains(pasted),
            "rejected element leaked into the refusal: {renderings}"
        );
        assert!(
            !renderings.contains("SYNTHETIC_TOKEN_NAME"),
            "an accepted element leaked into the refusal: {renderings}"
        );
        assert!(
            renderings.contains("upstream_env_names") && renderings.contains("element 1"),
            "refusal must render the column and the position: {renderings}"
        );
        assert!(
            db.routes_list(None).await.expect("list").items.is_empty(),
            "a refused declaration must leave no row"
        );

        db.routes_set(&sample("enricher")).await.expect("control");
        let listed = db.routes_list(None).await.expect("list");
        assert_eq!(listed.items.len(), 1, "control must round-trip");
        assert_eq!(
            listed.items[0].upstream_env_names,
            vec!["SYNTHETIC_TOKEN_NAME".to_owned()]
        );
    }

    /// The DECLARED residual of [`check_route_key`]: [`str::trim`] strips
    /// Unicode `White_Space` only, so a format-character pad is accepted and
    /// mints a row unreachable by the name the caller wrote. Locked so the
    /// docstring on [`SettingsError::InvalidRouteKey`] is checkable rather than
    /// asserted, and so widening the rule later shows up here.
    #[tokio::test]
    async fn zero_width_padded_agent_type_persists_as_an_unresolvable_key() {
        let db = open_seeded().await;
        for pad in ['\u{200b}', '\u{feff}', '\u{2060}'] {
            let padded = format!("{pad}enricher");
            db.routes_set(&sample(&padded))
                .await
                .expect("not White_Space, so the trim rule does not reach it");
            assert!(
                db.routes_get(&padded).await.expect("get").is_some(),
                "the padded key stored: {pad:?}"
            );
            assert_eq!(
                db.routes_get("enricher").await.expect("get"),
                None,
                "and is not resolvable by the name written: {pad:?}"
            );
        }
    }

    /// The remedy [`SettingsError::ProfileInUse`] asks the caller to perform,
    /// composed end to end: the referenced profile refuses to delete, retiring
    /// the route makes the SAME delete succeed, so the refusal is the reference
    /// and `routes_delete` is what clears it. A second delete of the same key is
    /// `Ok(false)` — absence is reported, never an error.
    ///
    /// The key screen is asserted while a real row exists, so a padded or blank
    /// key reaching the statement would be visible as both a wrong return and a
    /// touched row; without [`check_route_key`] such a key returns `Ok(false)`
    /// instead of the typed refusal.
    #[tokio::test]
    async fn routes_delete_retires_the_route_and_unblocks_the_profile_delete() {
        let db = open_seeded().await;
        db.routes_set(&sample("enricher")).await.expect("set");
        let count = async || db.routes_list(None).await.expect("list").items.len();

        let err = db.harness_delete("claude").await.expect_err("must refuse");
        assert!(
            matches!(err, SettingsError::ProfileInUse { .. }),
            "a referenced profile must refuse: {err:?}"
        );

        assert_eq!(count().await, 1, "the route to be screened against");
        for key in ["", " ", "\t", " enricher", "enricher\n"] {
            let err = db.routes_delete(key).await.expect_err("must refuse");
            assert!(
                matches!(err, SettingsError::InvalidRouteKey { .. }),
                "wrong variant for {key:?}: {err:?}"
            );
        }
        assert_eq!(count().await, 1, "a refused key must touch no row");

        assert!(
            db.routes_delete("enricher").await.expect("delete"),
            "a row went"
        );
        assert_eq!(count().await, 0);
        assert!(
            db.harness_delete("claude").await.expect("control"),
            "the retired route must unblock the profile delete"
        );
        assert!(
            !db.routes_delete("enricher").await.expect("second delete"),
            "absence is Ok(false), never an error"
        );
    }

    /// Only the NAMED route is retired: a second declaration under a different
    /// key is still readable afterwards and is the one surviving row.
    ///
    /// The composition test witnesses that a row goes and that the profile
    /// unblocks, and both hold for a statement that clears the whole table —
    /// selectivity has no witness there, so it needs one here.
    #[tokio::test]
    async fn routes_delete_leaves_every_other_route_in_place() {
        let db = open_seeded().await;
        db.routes_set(&sample("enricher")).await.expect("first");
        let mut judge = sample("judge");
        // A distinct referent, so the survivor differs from the deleted route in
        // more than its key.
        judge.profile_name = Some("codex".to_owned());
        db.routes_set(&judge).await.expect("second");
        assert_eq!(
            db.routes_list(None).await.expect("list").items.len(),
            2,
            "both declarations must be live before the delete"
        );

        assert!(
            db.routes_delete("enricher").await.expect("delete"),
            "a row went"
        );

        assert!(
            db.routes_get("judge").await.expect("get").is_some(),
            "a route under another key must survive the delete"
        );
        assert_eq!(db.routes_get("enricher").await.expect("get"), None);
        let listed = db.routes_list(None).await.expect("list");
        assert_eq!(listed.items.len(), 1, "only the named row may go");
        assert_eq!(listed.items[0].agent_type, "judge");
    }

    /// A corrupt array column names the COLUMN and the ROUTE and renders no
    /// stored element — the untyped-decode discipline, checked by a positive
    /// control that the sentinel really would have shown through.
    #[tokio::test]
    async fn corrupt_array_column_never_renders_a_stored_element() {
        let db = open_seeded().await;
        db.routes_set(&sample("enricher")).await.expect("set");
        let sentinel = "ELEMENT_THAT_MUST_NOT_RENDER";
        db.conn()
            .execute(
                "UPDATE agent_routes SET upstream_env_names = ?1 WHERE agent_type = 'enricher'",
                [Value::Text(format!("[{{\"k\":\"{sentinel}\"}}]"))],
            )
            .await
            .expect("corrupt the column");

        let err = db.routes_get("enricher").await.expect_err("must refuse");
        let rendered = format!("{err}|{err:?}");
        assert!(
            rendered.contains("upstream_env_names") && rendered.contains("\"enricher\""),
            "refusal must name the column and the route: {rendered}"
        );
        assert!(
            !rendered.contains(sentinel),
            "stored element leaked into the refusal: {rendered}"
        );
        // Positive control: the sentinel is present in what was decoded, so the
        // absence above is the discipline working and not an unreachable path.
        let mut rows = db
            .conn()
            .query(
                "SELECT upstream_env_names FROM agent_routes WHERE agent_type = 'enricher'",
                (),
            )
            .await
            .expect("re-read");
        let stored: String = rows.next().expect("row").get(0).expect("column");
        assert!(stored.contains(sentinel));
    }
}
