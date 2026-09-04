//! The `agent_routes` repo: the user-DECLARED binding from an `agent_type` to
//! the harness profile, model, sealed base policy and upstream command a spawn
//! uses (DL-188).
//!
//! Storage only. LOWERING a row into `hylla_harness::AgentRoute` is a
//! consumer's job in a wiring crate; keeping it out of here preserves the
//! `settings.db` boundary this crate owns — schema plus typed CRUD, nothing
//! that resolves policy.
//!
//! Secrets: [`AgentRouteRow::upstream_env_names`] holds variable NAMES
//! (HYLLA.md §12). Values are read from the environment at spawn time.

use libsql::{Row, Value};
use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::{SettingsDb, SettingsError, retry::execute_with_lock_retry, util, util::Listing};

/// One declared route, keyed by [`AgentRouteRow::agent_type`].
///
/// EXACTLY the nine persisted columns. A field of `hylla_harness::AgentRoute`
/// absent here is absent because it is not per-route state — adding a column to
/// hold one would mint the compiled-in policy HYLLA.md §1 forbids, or a second
/// source of truth for something `harness_profiles` or the sealed policy
/// already owns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRouteRow {
    /// The declaration key a caller resolves a spawn by.
    pub agent_type: String,
    /// Harness kind label, kept verbatim: no compiled vocabulary decides which
    /// kinds exist (HYLLA.md §1), and it is NOT derivable from the profile —
    /// `harness_profiles` stores no kind.
    pub kind: String,
    /// `harness_profiles.name` this route spawns through.
    pub profile_name: String,
    /// Model id handed to the harness.
    pub model: String,
    /// Reference to the lagom policy asset sealed at spawn — never the policy
    /// body, which would be free to diverge from the file the seal reads.
    pub base_policy_ref: String,
    /// `argv[0]` of the upstream command.
    pub upstream_command: String,
    /// Upstream arguments, stored as declared and never content-screened: an
    /// argv element has no other home, so a screen here would discard a working
    /// declaration on a guess (HYLLA.md §12, same boundary as
    /// `harness_profiles.argv`).
    pub upstream_args: Vec<String>,
    /// NAMES of the environment variables the upstream command needs — never
    /// their values, which have a home in the environment and never on disk.
    pub upstream_env_names: Vec<String>,
    /// Last-write time (UTC), set by the repo on every write.
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Upserts a route, stamping `updated_at = now()`.
    ///
    /// # Errors
    /// [`SettingsError::InvalidRouteKey`] when `agent_type` is not a usable
    /// lookup key; JSON serialization, timestamp formatting, or driver failures.
    pub async fn routes_set(&self, route: &AgentRouteRow) -> Result<(), SettingsError> {
        check_route_key(&route.agent_type)?;
        let args_json = serde_json::to_string(&route.upstream_args)?;
        let env_names_json = serde_json::to_string(&route.upstream_env_names)?;
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params: Vec<Value> = vec![
            Value::Text(route.agent_type.clone()),
            Value::Text(route.kind.clone()),
            Value::Text(route.profile_name.clone()),
            Value::Text(route.model.clone()),
            Value::Text(route.base_policy_ref.clone()),
            Value::Text(route.upstream_command.clone()),
            Value::Text(args_json),
            Value::Text(env_names_json),
            Value::Text(now),
        ];

        execute_with_lock_retry(
            || self.conn().execute(ROUTE_UPSERT_SQL, params.clone()),
            |_| std::future::ready(()),
        )
        .await?;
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
            .await?;
        match rows.next().await? {
            Some(row) => Ok(Some(row_to_route(&row)?)),
            None => Ok(None),
        }
    }

    /// Lists routes ordered by `agent_type` (drain / reported-truncation per
    /// SPEC §1.1.22).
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
/// DECLARATION and a compiled vocabulary is what HYLLA.md §1 forbids — and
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

/// The `SELECT` column list — 9 names, positions `0..=8`, EXACTLY the order
/// [`row_to_route`] indexes. Index contract: a name moved/added/removed here
/// silently misassigns every later field, so `route_columns_index_contract`
/// locks the order against a real row's `column_name`.
const ROUTE_COLUMNS: &str = "agent_type, kind, profile_name, model, base_policy_ref, \
     upstream_command, upstream_args, upstream_env_names, updated_at";

/// One atomic statement, so the lock retry replays it whole without partial work.
const ROUTE_UPSERT_SQL: &str = "INSERT INTO agent_routes (
        agent_type, kind, profile_name, model, base_policy_ref,
        upstream_command, upstream_args, upstream_env_names, updated_at
     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)
     ON CONFLICT(agent_type) DO UPDATE SET
        kind = excluded.kind, profile_name = excluded.profile_name,
        model = excluded.model, base_policy_ref = excluded.base_policy_ref,
        upstream_command = excluded.upstream_command,
        upstream_args = excluded.upstream_args,
        upstream_env_names = excluded.upstream_env_names,
        updated_at = excluded.updated_at";

/// Reconstructs an [`AgentRouteRow`] from a [`ROUTE_COLUMNS`]-shaped row.
fn row_to_route(row: &Row) -> Result<AgentRouteRow, SettingsError> {
    let agent_type: String = row.get(0)?;
    let kind: String = row.get(1)?;
    let profile_name: String = row.get(2)?;
    let model: String = row.get(3)?;
    let base_policy_ref: String = row.get(4)?;
    let upstream_command: String = row.get(5)?;
    let upstream_args: String = row.get(6)?;
    let upstream_env_names: String = row.get(7)?;
    let updated_at: String = row.get(8)?;

    Ok(AgentRouteRow {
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

    /// A route whose every column carries a distinct value, so a read-back that
    /// crossed two fields is visible rather than masked by shared content.
    fn sample(agent_type: &str) -> AgentRouteRow {
        AgentRouteRow {
            agent_type: agent_type.to_owned(),
            kind: "claude-code".to_owned(),
            profile_name: "claude".to_owned(),
            model: "opus".to_owned(),
            base_policy_ref: "packaging/lagom/researcher.toml".to_owned(),
            upstream_command: "claude".to_owned(),
            upstream_args: vec!["-p".to_owned(), "--json".to_owned()],
            // Synthetic NAMES; no real credential value appears in a fixture.
            upstream_env_names: vec!["HYLLA_TEST_TOKEN_NAME".to_owned()],
            updated_at: OffsetDateTime::UNIX_EPOCH,
        }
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
        assert!(read.updated_at > declared.updated_at, "repo must stamp now");
    }

    /// A route naming a `harness_profiles` row that does not exist is refused,
    /// and a seeded referent then persists — so the refusal is the missing row
    /// and not a blanket rejection.
    ///
    /// REGRESSION LOCK, NOT AN ORACLE. It rests on foreign-key enforcement,
    /// which `SettingsDb::open` now DECLARES and previously merely inherited
    /// from the driver default — so this test passed before that declaration
    /// existed and cannot witness it. The declaration's read-back is proved by
    /// `migrate::tests::enable_foreign_keys_refuses_when_the_pragma_cannot_take`.
    #[tokio::test]
    async fn routes_set_refuses_a_dangling_profile_name() {
        let unseeded = SettingsDb::open_in_memory().await.expect("open");
        let mut route = sample("enricher");
        route.profile_name = "no-such-profile".to_owned();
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
        let row = rows.next().await.expect("next").expect("row");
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
        ]
        .into_iter()
        .enumerate()
        {
            assert_eq!(
                row.column_name(i as i32).expect("column name"),
                expected,
                "column {i} moved"
            );
        }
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
        let stored: String = rows
            .next()
            .await
            .expect("next")
            .expect("row")
            .get(0)
            .expect("column");
        assert!(stored.contains(sentinel));
    }
}
