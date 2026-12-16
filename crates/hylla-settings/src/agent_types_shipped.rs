//! The agent types Hylla ships before a user changes anything, and the way back to them.
//!
//! Each shipped type has a fixed id, declared in `seed/agent_types.json`, and its seed record
//! is keyed by that id, so a type the user renamed is still the same shipped row. The seed follows
//! the conffile rule of [`conffile_verdict`]: a removed type stays removed, an edited one is
//! kept and reported, an unedited one moves to a newer shipped body. A shipped row passes the
//! checks a normal [`SettingsDb::agent_type_upsert`] makes, in the transaction it is written in,
//! but one: its start profile is checked against the start profiles the same release ships, not
//! the store, since the shipped types and the shipped start rows are seeded in either order.

use serde_json::Value as Json;

use super::{
    AgentTypeDeclaration, AgentTypeFreshOrKept, AgentTypeRow, COLUMNS, TABLE, WhenCutOff,
    check_model, check_name, check_naming_rule, declared_params, holder_of, row_to_agent_type,
};
use crate::db::{Query, Transaction, TransactionBehavior, Value};
use crate::lagom_assets::lagom_asset_declared_on;
use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::seed::{
    Conffile, ShippedDifference, ShippedSeedReport, canonical_hash, conffile_verdict,
    record_shipped, seed_read_first, shipped_row_id, unreadable,
};
use crate::start_rows::shipped_start_profile_names;
use crate::util;
use crate::{LagomAsset, ProfileName, SealDriverError, SettingsDb, SettingsError};

/// The shipped agent types: ordinary rows the user edits or removes like any other.
const SEED_AGENT_TYPES: &str = include_str!("../seed/agent_types.json");

/// The set a shipped agent type's `<set>/<id>` names.
pub(crate) const AGENT_TYPE_SEED_SET: &str = "agent_types";

/// One shipped agent type as [`SEED_AGENT_TYPES`] writes it. `deny_unknown_fields`, so a
/// misspelled key refuses the seed rather than shipping a type missing a field.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedAgentType {
    /// The fixed id: the row's id and the key of its seed record.
    id: String,
    declaration: SeedDeclaration,
    /// What earlier releases wrote under this id, so a row still holding one is known
    /// unedited even though no hash was recorded when it was written.
    previously_shipped: Vec<SeedDeclaration>,
}

/// Every declared field of one agent type, exactly as the conffile hash covers them. A body
/// with no `model` names none, as a body an earlier release shipped does.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedDeclaration {
    name: String,
    constitutions: Vec<String>,
    lagom_limit: String,
    profile: String,
    prompt_parts: Vec<String>,
    skills: Vec<String>,
    naming_rule: String,
    start_folder_rule: String,
    working_folder_rule: String,
    when_cut_off: String,
    fresh_or_kept: String,
    #[serde(default)]
    model: String,
}

impl SeedDeclaration {
    fn into_declaration(self, id: &str) -> Result<AgentTypeDeclaration, SettingsError> {
        let bad = |field: &str, raw: &str| {
            SettingsError::CorruptRow(format!(
                "shipped agent type {id:?}: unknown {field} {raw:?}"
            ))
        };
        let when_cut_off = WhenCutOff::declared(&self.when_cut_off)
            .ok_or_else(|| bad("when_cut_off", &self.when_cut_off))?;
        let fresh_or_kept = AgentTypeFreshOrKept::declared(&self.fresh_or_kept)
            .ok_or_else(|| bad("fresh_or_kept", &self.fresh_or_kept))?;
        Ok(AgentTypeDeclaration {
            name: self.name,
            constitutions: self.constitutions,
            lagom_limit: self.lagom_limit,
            profile: self.profile,
            prompt_parts: self.prompt_parts,
            skills: self.skills,
            naming_rule: self.naming_rule,
            start_folder_rule: self.start_folder_rule,
            working_folder_rule: self.working_folder_rule,
            when_cut_off,
            fresh_or_kept,
            model: self.model,
        })
    }
}

/// A shipped agent type, parsed and checked, with the hash of its body and of what earlier
/// releases shipped under its id.
struct ShippedAgentType {
    id: String,
    declaration: AgentTypeDeclaration,
    hash: String,
    previously_shipped: Vec<String>,
}

/// Parses [`SEED_AGENT_TYPES`].
fn shipped_agent_types() -> Result<Vec<ShippedAgentType>, SettingsError> {
    parse_shipped(SEED_AGENT_TYPES)
}

/// Parses a shipped agent-type file. A shipped name, naming rule or model the write would
/// refuse refuses the seed, so no shipped row can hold what a user could not write, and so does
/// a profile that is not empty and names no start profile this release ships.
fn parse_shipped(text: &str) -> Result<Vec<ShippedAgentType>, SettingsError> {
    let seeds: Vec<SeedAgentType> = serde_json::from_str(text)?;
    let start_profiles = shipped_start_profile_names()?;
    seeds
        .into_iter()
        .map(|seed| {
            let SeedAgentType {
                id,
                declaration,
                previously_shipped,
            } = seed;
            let previously_shipped = previously_shipped
                .into_iter()
                .map(|d| canonical_hash(&declared_json(&d.into_declaration(&id)?)))
                .collect::<Result<Vec<_>, _>>()?;
            let declaration = declaration.into_declaration(&id)?;
            check_name(&declaration.name)?;
            check_naming_rule(&declaration.naming_rule)?;
            check_model(&declaration.model)?;
            check_shipped_profile(&id, &declaration.profile, &start_profiles)?;
            Ok(ShippedAgentType {
                hash: canonical_hash(&declared_json(&declaration))?,
                id,
                declaration,
                previously_shipped,
            })
        })
        .collect()
}

/// Refuses a shipped profile that is not empty and names none of the start profiles in
/// `shipped`.
fn check_shipped_profile(
    id: &str,
    profile: &str,
    shipped: &[ProfileName],
) -> Result<(), SettingsError> {
    if profile.is_empty() || shipped.iter().any(|p| p.as_str() == profile) {
        return Ok(());
    }
    Err(SettingsError::CorruptRow(format!(
        "shipped agent type {id:?} names the unshipped start profile {profile:?}"
    )))
}

pub(crate) fn shipped_type_profile(id: &str) -> Result<Option<String>, SettingsError> {
    Ok(shipped_agent_types()?
        .into_iter()
        .find(|t| t.id == id)
        .map(|t| t.declaration.profile))
}

/// The declared fields the conffile hash covers: everything but the id and the timestamps.
/// An empty `model` is left out, so a body that names no model hashes the same with or
/// without the key, and an unedited row that names none still moves to a newer shipped body.
fn declared_json(d: &AgentTypeDeclaration) -> Json {
    let mut body = serde_json::json!({
        "name": d.name,
        "constitutions": d.constitutions,
        "lagom_limit": d.lagom_limit,
        "profile": d.profile,
        "prompt_parts": d.prompt_parts,
        "skills": d.skills,
        "naming_rule": d.naming_rule,
        "start_folder_rule": d.start_folder_rule,
        "working_folder_rule": d.working_folder_rule,
        "when_cut_off": d.when_cut_off.as_str(),
        "fresh_or_kept": d.fresh_or_kept.as_str(),
    });
    if !d.model.is_empty() {
        body["model"] = Json::from(d.model.as_str());
    }
    body
}

/// Binds [`declared_params`] as `?1..?12`, the time as `?13` and the fixed id as `?14`. A row
/// under the id keeps its `created_at`; a name another row holds fails the write, so callers
/// check the name first.
const SHIPPED_WRITE_SQL: &str = "INSERT INTO agent_types (
        name, constitutions, lagom_limit, profile, prompt_parts, skills,
        naming_rule, start_folder_rule, working_folder_rule, when_cut_off,
        fresh_or_kept, model, created_at, updated_at, uuid
     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13, ?14)
     ON CONFLICT(uuid) DO UPDATE SET
        name = excluded.name, constitutions = excluded.constitutions,
        lagom_limit = excluded.lagom_limit, profile = excluded.profile,
        prompt_parts = excluded.prompt_parts, skills = excluded.skills,
        naming_rule = excluded.naming_rule, start_folder_rule = excluded.start_folder_rule,
        working_folder_rule = excluded.working_folder_rule,
        when_cut_off = excluded.when_cut_off, fresh_or_kept = excluded.fresh_or_kept,
        model = excluded.model, updated_at = excluded.updated_at";

/// Writes the shipped body under its fixed id.
fn write_shipped(tx: &Transaction, t: &ShippedAgentType, now: &str) -> Result<(), SettingsError> {
    let mut params = declared_params(&t.declaration)?;
    params.push(Value::Text(now.to_owned()));
    params.push(Value::Text(t.id.clone()));
    tx.run(SHIPPED_WRITE_SQL, params).seal()?;
    Ok(())
}

/// The stored row with id `id`, read in the caller's transaction.
fn stored_by_id(tx: &Transaction, id: &str) -> Result<Option<AgentTypeRow>, SettingsError> {
    let mut rows = tx
        .query(
            &format!("SELECT {COLUMNS} FROM agent_types WHERE uuid = ?1"),
            [Value::Text(id.to_owned())],
        )
        .seal()?;
    rows.next().map(|row| row_to_agent_type(&row)).transpose()
}

/// Refuses a shipped type whose lagom limit names no ceiling, as the write does.
fn check_ceiling(tx: &Transaction, d: &AgentTypeDeclaration) -> Result<(), SettingsError> {
    if lagom_asset_declared_on(tx, LagomAsset::Policy, &d.lagom_limit)? {
        return Ok(());
    }
    Err(SettingsError::UnknownLagomAsset {
        kind: LagomAsset::Policy,
        table: TABLE,
        column: "lagom_limit",
        name: d.lagom_limit.clone(),
    })
}

/// Whether a row other than the shipped id holds the shipped name.
fn name_held_by_another(tx: &Transaction, t: &ShippedAgentType) -> Result<bool, SettingsError> {
    Ok(holder_of(tx, &t.declaration.name)?.is_some_and(|holder| holder != t.id))
}

impl SettingsDb {
    /// Reads the fields for a type and whether they come from its shipped declaration.
    /// A shipped type is visible before its first seed, but not after a rename or deletion.
    ///
    /// # Errors
    /// An unreadable declaration or a type not found by name.
    pub async fn agent_type_settings_fields(
        &self,
        name: &str,
    ) -> Result<(serde_json::Map<String, Json>, bool), SettingsError> {
        let name = name.to_owned();
        let (declaration, shipped) = self
            .conn()
            .with_read(move |conn| {
                let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred).seal()?;
                if let Some(row) = super::agent_type_on(&tx, super::AgentTypeKey::Name(&name))? {
                    return Ok((row.declaration, false));
                }
                let missing = || SettingsError::AgentTypeNotFound { id: name.clone() };
                // Reads do not apply upgrades: a shipped name or body can differ from what
                // launch uses after preparation (card b5c559cf-ea61-4b51-8feb-ccd433de87fc).
                let candidate = shipped_agent_types()?
                    .into_iter()
                    .find(|t| t.declaration.name == name)
                    .ok_or_else(missing)?;
                if crate::seed::seed_record(&tx, AGENT_TYPE_SEED_SET, &candidate.id)?.is_some()
                    || stored_by_id(&tx, &candidate.id)?.is_some()
                {
                    return Err(missing());
                }
                Ok((candidate.declaration, true))
            })
            .await?;
        let mut fields = declared_json(&declaration)
            .as_object()
            .cloned()
            .expect("declared fields are an object");
        fields.remove("profile");
        fields.insert("start_profile".to_owned(), Json::from(declaration.profile));
        fields.insert("model".to_owned(), Json::from(declaration.model));
        Ok((fields, shipped))
    }

    /// Seeds the shipped agent types under the dpkg conffile rule, in ONE transaction, taken
    /// only when a row or record is still to write.
    ///
    /// An id never seeded is inserted under that id. A row still holding what a seed wrote, or
    /// what an older release shipped, was never edited, so a changed shipped body replaces it. A
    /// row the user edited, a rename included, is KEPT and named in
    /// [`ShippedSeedReport::edited_kept`]. A seeded id the user deleted stays deleted. While a
    /// type of the user's holds a shipped name and no row has the shipped id, that shipped type
    /// is left out and not recorded: the user's row wins, and the shipped one lands at a later
    /// seed once the name is free. Keys in the report are `agent_types/<id>`.
    ///
    /// # Errors
    /// A malformed shipped seed, a shipped name, naming rule or lagom limit the write would
    /// refuse, a shipped profile that names no start profile this release ships, a stored row
    /// that does not read back, timestamp or driver failures.
    pub async fn seed_default_agent_types(&self) -> Result<ShippedSeedReport, SettingsError> {
        self.seed_agent_types(shipped_agent_types()?).await
    }

    /// Seeds `shipped` as [`Self::seed_default_agent_types`] describes.
    async fn seed_agent_types(
        &self,
        shipped: Vec<ShippedAgentType>,
    ) -> Result<ShippedSeedReport, SettingsError> {
        let now = util::now_rfc3339()?;
        seed_read_first(self.conn(), move |s| {
            let mut report = ShippedSeedReport::default();
            for t in &shipped {
                check_ceiling(s.tx(), &t.declaration)?;
                let stored = stored_by_id(s.tx(), &t.id)?;
                if name_held_by_another(s.tx(), t)? {
                    // A row under the id holds another name, so the user renamed it: their
                    // edit, kept. The shipped body cannot be written while another holds its
                    // name either way.
                    if stored.is_some() {
                        let key = shipped_row_id(AGENT_TYPE_SEED_SET, &t.id);
                        report.note(key, Conffile::EditedKept);
                    }
                    continue;
                }
                let current = stored
                    .map(|row| canonical_hash(&declared_json(&row.declaration)))
                    .transpose()?;
                let verdict = conffile_verdict(
                    s,
                    AGENT_TYPE_SEED_SET,
                    &t.id,
                    &t.hash,
                    &t.previously_shipped,
                    current.as_deref(),
                    &now,
                )?;
                if matches!(verdict, Conffile::Insert | Conffile::Replace) {
                    write_shipped(s.write()?, t, &now)?;
                }
                report.note(shipped_row_id(AGENT_TYPE_SEED_SET, &t.id), verdict);
            }
            Ok(report)
        })
        .await
    }

    /// Every shipped agent type whose stored row is not this release's body. A type the user
    /// deleted is not listed: deleting it was their choice.
    pub(crate) async fn agent_types_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let mut out = Vec::new();
        for t in shipped_agent_types()? {
            let shipped = declared_json(&t.declaration);
            let yours = match self.agent_type_get(&t.id).await {
                Ok(Some(stored)) => declared_json(&stored.declaration),
                Ok(None) => continue,
                Err(e @ (SettingsError::CorruptRow(_) | SettingsError::Json(_))) => unreadable(&e),
                Err(e) => return Err(e),
            };
            if canonical_hash(&yours)? != t.hash {
                out.push(ShippedDifference::new(
                    AGENT_TYPE_SEED_SET,
                    &t.id,
                    yours,
                    shipped,
                ));
            }
        }
        Ok(out)
    }

    /// Writes this release's agent type `id` over the stored row under the same id, bringing
    /// back one the user deleted, and records it as shipped so the next release moves it again.
    /// The checks, the write and the record share one transaction: a refusal writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] when no shipped type has `id`;
    /// [`SettingsError::AgentTypeRenamed`] when the row under `id` holds a name the user
    /// gave it, which a reset would take away; [`SettingsError::AgentTypeNameTaken`] when another
    /// type holds the shipped name; the write's own checks, timestamp or driver failures.
    pub(crate) async fn agent_type_reset_to_shipped(&self, id: &str) -> Result<(), SettingsError> {
        let shipped = shipped_agent_types()?
            .into_iter()
            .find(|t| t.id == id)
            .ok_or_else(|| SettingsError::NotShipped {
                id: shipped_row_id(AGENT_TYPE_SEED_SET, id),
            })?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                check_ceiling(&tx, &shipped.declaration)?;
                if let Some(stored) = stored_by_id(&tx, &shipped.id)?
                    && stored.declaration.name != shipped.declaration.name
                {
                    return Err(SettingsError::AgentTypeRenamed {
                        id: stored.id,
                        name: stored.declaration.name,
                    });
                }
                if name_held_by_another(&tx, &shipped)? {
                    return Err(SettingsError::AgentTypeNameTaken {
                        name: shipped.declaration.name.clone(),
                    });
                }
                write_shipped(&tx, &shipped, &now)?;
                record_shipped(&tx, AGENT_TYPE_SEED_SET, &shipped.id, &shipped.hash, &now)?;
                commit_migration_tx(tx)
            })
            .await
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;

    use super::*;

    const BUILDER: &str = "3f6c2a1e-8d4b-4e7a-9c15-2b7e0d9a4f61";
    const RESEARCHER: &str = "a8d47e02-5c1f-4b39-8e6a-71f3c09b2d5e";
    const ORCH: &str = "c2e95b7d-1a60-4f8c-b4d3-9e0a6f27c18b";
    const PLANNER: &str = "5b1e9c47-2d8a-4f63-a0e5-8c7d3b6f2a19";
    const VERIFIER: &str = "e7a3d580-6b2c-4e91-9f4d-1a8c5e0b7d36";
    /// Every shipped id, in the order the shipped file lists them.
    const ALL: [&str; 5] = [BUILDER, RESEARCHER, ORCH, PLANNER, VERIFIER];

    /// The reset id of shipped type `id`, as a review lists it.
    fn reset_id(id: &str) -> String {
        shipped_row_id(AGENT_TYPE_SEED_SET, id)
    }

    /// The keys a seed report names for shipped types `ids`.
    fn keys(ids: &[&str]) -> Vec<String> {
        ids.iter().map(|id| reset_id(id)).collect()
    }

    /// The shipped file with `field` of entry `index` set to `value`.
    fn shipped_with(index: usize, field: &str, value: &str) -> String {
        let mut file: Json = serde_json::from_str(SEED_AGENT_TYPES).expect("the shipped file");
        file[index]["declaration"][field] = Json::from(value);
        file.to_string()
    }

    fn shipped(id: &str) -> ShippedAgentType {
        shipped_agent_types()
            .expect("the shipped seed parses")
            .into_iter()
            .find(|t| t.id == id)
            .expect("a shipped id")
    }

    /// An in-memory store holding the shipped start rows and no agent type, so a write of a
    /// shipped body finds the start profile it names.
    async fn with_start_rows() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_start_rows()
            .await
            .expect("seed the start rows");
        db
    }

    async fn seeded() -> SettingsDb {
        let db = with_start_rows().await;
        db.seed_default_agent_types().await.expect("seed");
        db
    }

    /// The file at `path`, opened, with the shipped start rows.
    async fn open_file(path: &Utf8PathBuf) -> SettingsDb {
        let db = SettingsDb::open(path).await.expect("open the file");
        db.seed_default_start_rows()
            .await
            .expect("seed the start rows");
        db
    }

    fn temp_file() -> (tempfile::TempDir, Utf8PathBuf) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        (dir, path)
    }

    /// Every column of the row under `id`, as stored, or `None` when there is none.
    async fn raw_row(db: &SettingsDb, id: &str) -> Option<Vec<Value>> {
        let width = COLUMNS.split(',').count();
        db.conn()
            .query(
                &format!("SELECT {COLUMNS} FROM agent_types WHERE uuid = ?1"),
                [Value::Text(id.to_owned())],
            )
            .await
            .expect("read the row")
            .next()
            .map(|row| {
                (0..width)
                    .map(|i| row.get::<Value>(i).expect("column"))
                    .collect()
            })
    }

    /// The seed record of `id`, as stored, or `None` when there is none.
    async fn raw_record(db: &SettingsDb, id: &str) -> Option<Vec<Value>> {
        db.conn()
            .query(
                "SELECT seeded_at, seeded_hash FROM shipped_seed_rows
                 WHERE seed_set = ?1 AND seed_key = ?2",
                [
                    Value::Text(AGENT_TYPE_SEED_SET.to_owned()),
                    Value::Text(id.to_owned()),
                ],
            )
            .await
            .expect("read the record")
            .next()
            .map(|row| {
                vec![
                    row.get::<Value>(0).expect("seeded_at"),
                    row.get::<Value>(1).expect("seeded_hash"),
                ]
            })
    }

    async fn declaration(db: &SettingsDb, id: &str) -> Option<AgentTypeDeclaration> {
        db.agent_type_get(id)
            .await
            .expect("get")
            .map(|row| row.declaration)
    }

    /// The ids a review lists for this set.
    async fn reviewed(db: &SettingsDb) -> Vec<String> {
        db.shipped_differences()
            .await
            .expect("review")
            .into_iter()
            .filter(|d| d.set == AGENT_TYPE_SEED_SET)
            .map(|d| d.id)
            .collect()
    }

    /// One shipped type as a list reads it: its id, name, naming rule, start profile, lagom limit
    /// and model. Every shipped type counts from 1 and starts with `claude-code`.
    fn counted<'a>(id: &'a str, name: &'a str, limit: &'a str, model: &'a str) -> [&'a str; 6] {
        [id, name, "{type}{n}", "claude-code", limit, model]
    }

    /// A fresh store holds exactly the five shipped types under their fixed ids, each with its
    /// naming rule, start profile, lagom limit and model.
    ///
    /// Red: in `seed/agent_types.json`, set the verifier's `"lagom_limit"` to `"planner"`.
    #[tokio::test]
    async fn a_fresh_store_holds_exactly_the_five_shipped_types() {
        let db = with_start_rows().await;
        let report = db.seed_default_agent_types().await.expect("seed");
        assert_eq!(report.inserted, keys(&ALL), "{report:?}");
        let listed = db.agent_type_list(None).await.expect("list");
        let found: Vec<[&str; 6]> = listed
            .items
            .iter()
            .map(|row| {
                let d = &row.declaration;
                [
                    row.id.as_str(),
                    d.name.as_str(),
                    d.naming_rule.as_str(),
                    d.profile.as_str(),
                    d.lagom_limit.as_str(),
                    d.model.as_str(),
                ]
            })
            .collect();
        let opus = "claude-opus-5-5";
        assert_eq!(
            found,
            [
                counted(BUILDER, "builder", "builder", opus),
                counted(ORCH, "orch", "orchestrator", "claude-fable-5-2"),
                counted(PLANNER, "planner", "planner", opus),
                counted(RESEARCHER, "researcher", "researcher", opus),
                counted(VERIFIER, "verifier", "board-agent", opus),
            ]
        );
        let again = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(
            again,
            ShippedSeedReport::default(),
            "a second seed has nothing to do"
        );
    }

    /// Every shipped type counts its agents from 1 with no dash, the orch too, so any number of
    /// each can run at once.
    ///
    /// Red: in `seed/agent_types.json`, set the orch's `"naming_rule"` back to `"{type}"`.
    #[tokio::test]
    async fn every_shipped_naming_rule_counts_from_one() {
        let db = with_start_rows().await;
        db.seed_default_agent_types().await.expect("seed");
        let listed = db.agent_type_list(None).await.expect("list");
        let rules: Vec<(&str, &str)> = listed
            .items
            .iter()
            .map(|row| {
                (
                    row.declaration.name.as_str(),
                    row.declaration.naming_rule.as_str(),
                )
            })
            .collect();
        assert_eq!(
            rules,
            [
                ("builder", "{type}{n}"),
                ("orch", "{type}{n}"),
                ("planner", "{type}{n}"),
                ("researcher", "{type}{n}"),
                ("verifier", "{type}{n}"),
            ]
        );
    }

    /// Each shipped body is one a person could write: the normal create accepts it on a store
    /// holding only the shipped start rows, and stores it as shipped.
    #[tokio::test]
    async fn every_shipped_entry_passes_the_writes_own_checks() {
        let db = with_start_rows().await;
        for t in shipped_agent_types().expect("the shipped seed parses") {
            let row = db
                .agent_type_upsert(None, &t.declaration.stated())
                .await
                .unwrap_or_else(|e| panic!("{}: {e}", t.declaration.name));
            assert_eq!(row.declaration, t.declaration);
        }
    }

    /// The shipped file holds no headless default, and empty constitutions, first-prompt parts
    /// and skills; the two cut-off and done choices are the code's own defaults. The start
    /// profiles are pinned by `every_shipped_type_starts_with_claude_code`.
    #[test]
    fn the_shipped_file_holds_no_headless_default_and_no_parts_to_point_at() {
        let lowered = SEED_AGENT_TYPES.to_lowercase();
        assert!(!lowered.contains("headless"), "no headless default ships");
        let types = shipped_agent_types().expect("the shipped seed parses");
        let mut names: Vec<&str> = types.iter().map(|t| t.declaration.name.as_str()).collect();
        names.sort_unstable();
        assert_eq!(
            names,
            ["builder", "orch", "planner", "researcher", "verifier"]
        );
        for t in &types {
            let d = &t.declaration;
            assert!(d.constitutions.is_empty(), "{}", d.name);
            assert!(d.prompt_parts.is_empty(), "{}", d.name);
            assert!(d.skills.is_empty(), "{}", d.name);
            assert_eq!(d.when_cut_off, WhenCutOff::default(), "{}", d.name);
            assert_eq!(
                d.fresh_or_kept,
                AgentTypeFreshOrKept::default(),
                "{}",
                d.name
            );
        }
    }

    /// Every shipped type starts with the shipped `claude-code` start profile, which the same
    /// release ships.
    ///
    /// Red: in `seed/agent_types.json`, set the planner's `"profile"` to `""`.
    #[test]
    fn every_shipped_type_starts_with_claude_code() {
        let types = shipped_agent_types().expect("the shipped seed parses");
        let mut profiles: Vec<(&str, &str)> = types
            .iter()
            .map(|t| &t.declaration)
            .map(|d| (d.name.as_str(), d.profile.as_str()))
            .collect();
        profiles.sort_unstable();
        assert_eq!(
            profiles,
            [
                ("builder", "claude-code"),
                ("orch", "claude-code"),
                ("planner", "claude-code"),
                ("researcher", "claude-code"),
                ("verifier", "claude-code"),
            ]
        );
        let shipped = shipped_start_profile_names().expect("start profiles");
        assert!(
            shipped.iter().any(|p| p.as_str() == "claude-code"),
            "{shipped:?}"
        );
    }

    /// A fresh store seeds the shipped types and the shipped start rows in either order, and
    /// ends with the same types and the `claude-code` profile they name. The control is the
    /// normal write: once both are seeded, it accepts the shipped builder's body as it is.
    #[tokio::test]
    async fn a_fresh_store_seeds_the_types_and_the_start_rows_in_either_order() {
        let claude_code = ProfileName::parse("claude-code").expect("a profile name");
        for types_first in [true, false] {
            let db = SettingsDb::open_in_memory().await.expect("open");
            if types_first {
                db.seed_default_agent_types().await.expect("seed types");
                db.seed_default_start_rows().await.expect("seed rows");
            } else {
                db.seed_default_start_rows().await.expect("seed rows");
                db.seed_default_agent_types().await.expect("seed types");
            }
            for id in ALL {
                assert_eq!(
                    declaration(&db, id).await,
                    Some(shipped(id).declaration),
                    "{id}, types first: {types_first}"
                );
            }
            db.start_profile_get(&claude_code)
                .await
                .expect("the claude-code start profile is seeded");
            db.agent_type_upsert(Some(BUILDER), &shipped(BUILDER).declaration.stated())
                .await
                .expect("control: the write accepts the shipped builder");
        }
    }

    /// A store seeded by the release whose builder and researcher named no start profile moves
    /// the unedited builder to `claude-code` under the same id, and keeps the researcher the
    /// user edited, named in the report. The builder has no seed record, so only its
    /// `previously_shipped` body marks it unedited. The control is the orch, whose body did not
    /// change: the seed leaves it alone and reports nothing for it.
    #[tokio::test]
    async fn an_unedited_type_moves_to_the_start_profile_and_an_edited_one_is_kept() {
        let mut file: Json = serde_json::from_str(SEED_AGENT_TYPES).expect("the shipped file");
        for index in [0_usize, 1] {
            file[index]["declaration"]["profile"] = Json::from("");
            file[index]["declaration"]
                .as_object_mut()
                .expect("a body")
                .remove("model");
            file[index]["previously_shipped"] = Json::Array(Vec::new());
        }
        let earlier = parse_shipped(&file.to_string()).expect("earlier file");
        let db = with_start_rows().await;
        db.seed_agent_types(earlier).await.expect("earlier seed");
        db.conn()
            .execute(
                "DELETE FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
                [
                    Value::Text(AGENT_TYPE_SEED_SET.to_owned()),
                    Value::Text(BUILDER.to_owned()),
                ],
            )
            .await
            .expect("a builder row seeded before records were kept");
        let created_at = db
            .agent_type_get(BUILDER)
            .await
            .expect("get")
            .expect("row")
            .created_at;
        let mut edited = declaration(&db, RESEARCHER)
            .await
            .expect("the earlier researcher");
        assert_eq!(edited.profile, "", "the earlier release named no profile");
        edited.skills = vec!["research-and-debate".to_owned()];
        db.agent_type_upsert(Some(RESEARCHER), &edited.stated())
            .await
            .expect("edit");

        let report = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(report.updated, keys(&[BUILDER]), "{report:?}");
        assert_eq!(report.edited_kept, keys(&[RESEARCHER]), "{report:?}");
        assert!(report.inserted.is_empty(), "{report:?}");
        let moved = declaration(&db, BUILDER).await.expect("the builder");
        assert_eq!(moved, shipped(BUILDER).declaration);
        assert_eq!(moved.profile, "claude-code");
        let moved_at = db
            .agent_type_get(BUILDER)
            .await
            .expect("get")
            .expect("row")
            .created_at;
        assert_eq!(moved_at, created_at, "the same row, moved");
        assert_eq!(declaration(&db, RESEARCHER).await, Some(edited));
        assert_eq!(
            declaration(&db, ORCH).await,
            Some(shipped(ORCH).declaration)
        );
    }

    /// A store seeded by a release whose types named no model, holding the rows and records that
    /// release wrote, moves the unedited builder, researcher, orch and planner to the bodies with
    /// a model at the next seed: the report names them updated, not kept. Each record holds the
    /// hash that release wrote, of a body with no `model` key at all. The control is the
    /// verifier, whose body keeps its model in both files: the seed leaves it alone.
    ///
    /// Red: in `declared_json`, change `if !d.model.is_empty() {` to `if true {`.
    #[tokio::test]
    async fn an_unedited_type_from_today_moves_to_the_body_with_a_model() {
        let mut file: Json = serde_json::from_str(SEED_AGENT_TYPES).expect("the shipped file");
        let mut written = Vec::new();
        for index in [0_usize, 1, 2, 3] {
            let id = file[index]["id"].as_str().expect("an id").to_owned();
            let body = file[index]["declaration"].as_object_mut().expect("a body");
            body.remove("model");
            written.push((id, Json::Object(body.clone())));
        }
        let earlier = parse_shipped(&file.to_string()).expect("the earlier file");
        let db = with_start_rows().await;
        db.seed_agent_types(earlier).await.expect("earlier seed");
        for (id, body) in &written {
            db.conn()
                .execute(
                    "UPDATE shipped_seed_rows SET seeded_hash = ?1
                     WHERE seed_set = ?2 AND seed_key = ?3",
                    [
                        Value::Text(canonical_hash(body).expect("a hash")),
                        Value::Text(AGENT_TYPE_SEED_SET.to_owned()),
                        Value::Text(id.clone()),
                    ],
                )
                .await
                .expect("the record as the earlier release wrote it");
        }
        let builder = declaration(&db, BUILDER).await.expect("the builder");
        assert_eq!(builder.model, "", "the earlier release named no model");

        let report = db.seed_default_agent_types().await.expect("this release");
        assert_eq!(
            report.updated,
            keys(&[BUILDER, RESEARCHER, ORCH, PLANNER]),
            "{report:?}"
        );
        assert!(report.edited_kept.is_empty(), "{report:?}");
        assert!(report.inserted.is_empty(), "{report:?}");
        for id in ALL {
            assert_eq!(
                declaration(&db, id).await,
                Some(shipped(id).declaration),
                "{id}"
            );
        }
        let models: Vec<(String, String)> = ALL
            .iter()
            .map(|id| {
                let d = shipped(id).declaration;
                (d.name, d.model)
            })
            .collect();
        let opus = || "claude-opus-5-5".to_owned();
        assert_eq!(
            models,
            [
                ("builder".to_owned(), opus()),
                ("researcher".to_owned(), opus()),
                ("orch".to_owned(), "claude-fable-5-2".to_owned()),
                ("planner".to_owned(), opus()),
                ("verifier".to_owned(), opus()),
            ]
        );
    }

    /// The shipped file as the release before this one wrote it: its orch named by `{type}`, with
    /// no start profile and no model, and no planner or verifier.
    fn the_file_before() -> String {
        let mut file: Json = serde_json::from_str(SEED_AGENT_TYPES).expect("the shipped file");
        let types = file.as_array_mut().expect("a list");
        types.retain(|t| t["id"] != PLANNER && t["id"] != VERIFIER);
        let orch = types
            .iter_mut()
            .find(|t| t["id"] == ORCH)
            .expect("the orch");
        orch["declaration"] = orch["previously_shipped"][0].clone();
        orch["previously_shipped"] = Json::Array(Vec::new());
        file.to_string()
    }

    /// A store the release before this one seeded, holding the rows and records it wrote.
    async fn seeded_before() -> SettingsDb {
        let db = with_start_rows().await;
        let before = parse_shipped(&the_file_before()).expect("the file before");
        db.seed_agent_types(before).await.expect("the seed before");
        db
    }

    /// A store the release before this one seeded moves to this release's bodies at the next
    /// seed. The unedited orch becomes `{type}{n}` on `claude-code` with its model, under the same
    /// id: when its record holds that release's hash, and when it has no record and only
    /// `previously_shipped` marks it. The builder and the researcher are this release's bodies,
    /// and the planner and the verifier are inserted.
    ///
    /// Red: in `conffile_verdict`, change `recorded.as_deref() == Some(cur)` to `false`.
    #[tokio::test]
    async fn an_unedited_orch_from_before_moves_to_orch_n_on_claude_code() {
        let db = seeded_before().await;
        let before = db.agent_type_get(ORCH).await.expect("get").expect("row");
        assert_eq!(before.declaration.naming_rule, "{type}", "the orch before");
        let report = db.seed_default_agent_types().await.expect("this release");
        assert_eq!(report.updated, keys(&[ORCH]), "{report:?}");
        assert_eq!(report.inserted, keys(&[PLANNER, VERIFIER]), "{report:?}");
        assert!(report.edited_kept.is_empty(), "{report:?}");
        for id in ALL {
            assert_eq!(
                declaration(&db, id).await,
                Some(shipped(id).declaration),
                "{id}"
            );
        }
        let moved = db.agent_type_get(ORCH).await.expect("get").expect("row");
        assert_eq!(moved.created_at, before.created_at, "the same row, moved");
        let d = &moved.declaration;
        assert_eq!(
            [d.naming_rule.as_str(), d.profile.as_str(), d.model.as_str(),],
            ["{type}{n}", "claude-code", "claude-fable-5-2"]
        );

        let unrecorded = seeded_before().await;
        unrecorded
            .conn()
            .execute(
                "DELETE FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
                [
                    Value::Text(AGENT_TYPE_SEED_SET.to_owned()),
                    Value::Text(ORCH.to_owned()),
                ],
            )
            .await
            .expect("an orch row seeded before records were kept");
        let report = unrecorded
            .seed_default_agent_types()
            .await
            .expect("this release");
        assert_eq!(report.updated, keys(&[ORCH]), "{report:?}");
        assert_eq!(
            declaration(&unrecorded, ORCH).await,
            Some(shipped(ORCH).declaration)
        );
    }

    /// An orch the user edited under the release before this one is kept at the next seed and
    /// named in the report; the other types still seed.
    ///
    /// Red: in `conffile_verdict`, change the last arm `(Some(_), Some(_)) => Conffile::EditedKept`
    /// to `(Some(_), Some(_)) => Conffile::Replace`.
    #[tokio::test]
    async fn an_edited_orch_from_before_is_kept_and_reported() {
        let db = seeded_before().await;
        let mut edited = declaration(&db, ORCH).await.expect("the orch before");
        edited.working_folder_rule = "lanes/wt-{name}".to_owned();
        db.agent_type_upsert(Some(ORCH), &edited.stated())
            .await
            .expect("edit");
        let report = db.seed_default_agent_types().await.expect("this release");
        assert_eq!(report.edited_kept, keys(&[ORCH]), "{report:?}");
        assert!(report.updated.is_empty(), "{report:?}");
        assert_eq!(report.inserted, keys(&[PLANNER, VERIFIER]), "{report:?}");
        assert_eq!(declaration(&db, ORCH).await, Some(edited));
    }

    /// A user who clears the profile of a shipped builder or researcher keeps that edit at the
    /// next seed, although the cleared body equals one an earlier release shipped: the row has a
    /// seed record, and the record is the baseline. The control beside it is
    /// `an_unedited_type_moves_to_the_start_profile_and_an_edited_one_is_kept`, where an untouched
    /// row with no record still moves. Control for this test: letting `conffile_verdict` treat a
    /// recorded row that equals a `previously_shipped` body as unedited turns it red.
    #[tokio::test]
    async fn a_cleared_profile_survives_the_next_seed() {
        let db = seeded().await;
        for id in [BUILDER, RESEARCHER] {
            let mut cleared = declaration(&db, id).await.expect("the shipped type");
            assert_eq!(cleared.profile, "claude-code", "{id}");
            cleared.profile = String::new();
            db.agent_type_upsert(Some(id), &cleared.stated())
                .await
                .expect("clear the profile");
        }

        let report = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(
            report.edited_kept,
            keys(&[BUILDER, RESEARCHER]),
            "{report:?}"
        );
        assert!(report.updated.is_empty(), "{report:?}");
        for id in [BUILDER, RESEARCHER] {
            let kept = declaration(&db, id).await.expect("the type");
            assert_eq!(kept.profile, "", "{id}: the cleared profile is kept");
        }
    }

    /// A type row the seed first meets already edited stays the user's when the user later sets it
    /// to a body an earlier release shipped. A type's row gets its id only from a seed, so the
    /// store is one whose row was seeded before records were kept; the record with no hash is then
    /// written by the ordinary seed.
    #[tokio::test]
    #[ignore = "turn back on and fix once the feature is built; card edge-a-row-first-met-edited-then-set-to-an-old-shipped-body-is-replaced-at-reseed-2026-11-24"]
    async fn a_row_first_met_edited_stays_the_users_after_it_takes_an_old_body() {
        let db = seeded().await;
        let mut own = shipped(BUILDER).declaration;
        own.skills = vec!["research-and-debate".to_owned()];
        db.agent_type_upsert(Some(BUILDER), &own.stated())
            .await
            .expect("the user's own builder");
        db.conn()
            .execute(
                "DELETE FROM shipped_seed_rows WHERE seed_set = ?1 AND seed_key = ?2",
                [
                    Value::Text(AGENT_TYPE_SEED_SET.to_owned()),
                    Value::Text(BUILDER.to_owned()),
                ],
            )
            .await
            .expect("a builder row seeded before records were kept");
        let report = db.seed_default_agent_types().await.expect("first seed");
        assert_eq!(report.edited_kept, keys(&[BUILDER]), "{report:?}");

        let mut old_body = shipped(BUILDER).declaration;
        old_body.profile = String::new();
        old_body.model = String::new();
        db.agent_type_upsert(Some(BUILDER), &old_body.stated())
            .await
            .expect("set to the body an earlier release shipped");
        let report = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(report.edited_kept, keys(&[BUILDER]), "{report:?}");
        assert!(report.updated.is_empty(), "{report:?}");
        assert_eq!(declaration(&db, BUILDER).await, Some(old_body));
    }

    /// A removed shipped type stays removed at the next seed and after a real close and
    /// reopen of the file, and a review does not list it.
    #[tokio::test]
    async fn a_removed_type_stays_removed_after_a_seed_and_a_reopen() {
        let (_dir, path) = temp_file();
        let db = open_file(&path).await;
        db.seed_default_agent_types().await.expect("seed");
        assert!(db.agent_type_delete(BUILDER).await.expect("remove"));
        let report = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(report, ShippedSeedReport::default(), "{report:?}");
        assert_eq!(
            declaration(&db, BUILDER).await,
            None,
            "removal survives a seed"
        );
        drop(db);

        let db = open_file(&path).await;
        let report = db
            .seed_default_agent_types()
            .await
            .expect("seed after reopen");
        assert_eq!(report, ShippedSeedReport::default(), "{report:?}");
        assert_eq!(
            declaration(&db, BUILDER).await,
            None,
            "removal survives a reopen"
        );
        assert!(declaration(&db, ORCH).await.is_some(), "the others stay");
        assert_eq!(reviewed(&db).await, Vec::<String>::new());
    }

    /// An edited shipped type is kept and reported at the next seed, and again after a real
    /// close and reopen of the file.
    #[tokio::test]
    async fn an_edited_type_is_kept_and_reported_across_a_reopen() {
        let (_dir, path) = temp_file();
        let db = open_file(&path).await;
        db.seed_default_agent_types().await.expect("seed");
        let mut edited = shipped(RESEARCHER).declaration;
        edited.skills = vec!["research-and-debate".to_owned()];
        db.agent_type_upsert(Some(RESEARCHER), &edited.stated())
            .await
            .expect("edit");
        let report = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(report.edited_kept, keys(&[RESEARCHER]), "{report:?}");
        assert_eq!(declaration(&db, RESEARCHER).await, Some(edited.clone()));
        drop(db);

        let db = open_file(&path).await;
        let report = db
            .seed_default_agent_types()
            .await
            .expect("seed after reopen");
        assert_eq!(report.edited_kept, keys(&[RESEARCHER]), "{report:?}");
        assert!(
            report.inserted.is_empty() && report.updated.is_empty(),
            "{report:?}"
        );
        assert_eq!(declaration(&db, RESEARCHER).await, Some(edited));
    }

    /// A row still holding what an earlier release wrote, recorded with that body's hash, is
    /// unedited, so the next seed moves it to this release's body under the same id.
    #[tokio::test]
    async fn an_unedited_type_moves_to_a_newer_shipped_body() {
        let db = seeded().await;
        let created_at = db
            .agent_type_get(ORCH)
            .await
            .expect("get")
            .expect("row")
            .created_at;
        let mut earlier = shipped(ORCH).declaration;
        earlier.naming_rule = "orch-{n}".to_owned();
        db.conn()
            .execute(
                "UPDATE agent_types SET naming_rule = ?1 WHERE uuid = ?2",
                [
                    Value::Text(earlier.naming_rule.clone()),
                    Value::Text(ORCH.to_owned()),
                ],
            )
            .await
            .expect("the body an earlier release wrote");
        let earlier_hash = canonical_hash(&declared_json(&earlier)).expect("hash");
        db.conn()
            .execute(
                "UPDATE shipped_seed_rows SET seeded_hash = ?1
                 WHERE seed_set = ?2 AND seed_key = ?3",
                [
                    Value::Text(earlier_hash),
                    Value::Text(AGENT_TYPE_SEED_SET.to_owned()),
                    Value::Text(ORCH.to_owned()),
                ],
            )
            .await
            .expect("the record an earlier release kept");

        let report = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(report.updated, keys(&[ORCH]), "{report:?}");
        let row = db.agent_type_get(ORCH).await.expect("get").expect("row");
        assert_eq!(row.declaration, shipped(ORCH).declaration);
        assert_eq!(row.created_at, created_at, "the same row, moved");
        assert_eq!(
            raw_record(&db, ORCH).await.expect("record")[1],
            Value::Text(shipped(ORCH).hash),
            "the record holds this release's hash"
        );
    }

    /// A reset brings a removed shipped type back under the SAME id with the shipped body,
    /// records it as shipped, and the next seed finds nothing to do.
    #[tokio::test]
    async fn a_reset_brings_a_removed_type_back_with_the_same_id() {
        let db = seeded().await;
        assert!(db.agent_type_delete(ORCH).await.expect("remove"));
        db.reset_to_shipped(&reset_id(ORCH)).await.expect("reset");
        let back = db.agent_type_get(ORCH).await.expect("get").expect("back");
        assert_eq!(back.id, ORCH);
        assert_eq!(back.declaration, shipped(ORCH).declaration);
        assert_eq!(
            raw_record(&db, ORCH).await.expect("record")[1],
            Value::Text(shipped(ORCH).hash)
        );
        let report = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(report, ShippedSeedReport::default(), "{report:?}");
    }

    /// A reset of a shipped type the user renamed is refused naming the row's id and its
    /// current name, and the row and its seed record stay byte for byte. Renaming it back is
    /// the control: the same reset then succeeds.
    #[tokio::test]
    async fn a_reset_of_a_renamed_type_is_refused_naming_it_and_writes_nothing() {
        let db = seeded().await;
        let mut renamed = shipped(BUILDER).declaration;
        renamed.name = "my-builder".to_owned();
        db.agent_type_upsert(Some(BUILDER), &renamed.stated())
            .await
            .expect("rename");
        let row_before = raw_row(&db, BUILDER).await.expect("row");
        let record_before = raw_record(&db, BUILDER).await.expect("record");

        let err = db
            .reset_to_shipped(&reset_id(BUILDER))
            .await
            .expect_err("a renamed shipped type must not be reset");
        assert!(
            matches!(
                &err,
                SettingsError::AgentTypeRenamed { id, name }
                    if id == BUILDER && name == "my-builder"
            ),
            "{err:?}"
        );
        let shown = err.to_string();
        assert!(
            shown.contains(BUILDER) && shown.contains("my-builder"),
            "{shown}"
        );
        assert_eq!(raw_row(&db, BUILDER).await, Some(row_before));
        assert_eq!(raw_record(&db, BUILDER).await, Some(record_before));

        let mut back = renamed;
        back.name = "builder".to_owned();
        db.agent_type_upsert(Some(BUILDER), &back.stated())
            .await
            .expect("rename back");
        db.reset_to_shipped(&reset_id(BUILDER))
            .await
            .expect("control: the same reset once the name is back");
        assert_eq!(
            declaration(&db, BUILDER).await,
            Some(shipped(BUILDER).declaration)
        );
    }

    /// While another type holds the shipped name, a reset is refused naming it, the other
    /// row stays as it is, the shipped id stays absent and its record unchanged.
    #[tokio::test]
    async fn a_reset_when_another_type_holds_the_shipped_name_is_refused() {
        let db = seeded().await;
        assert!(db.agent_type_delete(RESEARCHER).await.expect("remove"));
        let mut theirs = shipped(RESEARCHER).declaration;
        theirs.skills = vec!["their-own".to_owned()];
        let other = db
            .agent_type_upsert(None, &theirs.stated())
            .await
            .expect("the user's own type takes the name");
        assert_ne!(other.id, RESEARCHER);
        let other_before = raw_row(&db, &other.id).await.expect("row");
        let record_before = raw_record(&db, RESEARCHER).await.expect("record");

        let err = db
            .reset_to_shipped(&reset_id(RESEARCHER))
            .await
            .expect_err("a reset must not take another type's name");
        assert!(
            matches!(&err, SettingsError::AgentTypeNameTaken { name } if name == "researcher"),
            "{err:?}"
        );
        assert_eq!(raw_row(&db, &other.id).await, Some(other_before));
        assert_eq!(raw_row(&db, RESEARCHER).await, None);
        assert_eq!(raw_record(&db, RESEARCHER).await, Some(record_before));
    }

    /// A type of the user's that holds a shipped name before the first seed keeps it: the
    /// seed writes the other shipped types, and no row or record for that one. Once the user
    /// removes their type, the next seed writes the shipped one under its fixed id.
    #[tokio::test]
    async fn a_seed_leaves_a_shipped_name_the_user_already_holds() {
        let db = with_start_rows().await;
        let mut theirs = shipped(BUILDER).declaration;
        theirs.naming_rule = "b-{n}".to_owned();
        let other = db
            .agent_type_upsert(None, &theirs.stated())
            .await
            .expect("the user's own builder");
        let report = db.seed_default_agent_types().await.expect("seed");
        assert_eq!(
            report.inserted,
            keys(&[RESEARCHER, ORCH, PLANNER, VERIFIER]),
            "{report:?}"
        );
        assert_eq!(raw_row(&db, BUILDER).await, None);
        assert_eq!(raw_record(&db, BUILDER).await, None);
        assert_eq!(declaration(&db, &other.id).await, Some(theirs));

        assert!(
            db.agent_type_delete(&other.id)
                .await
                .expect("free the name")
        );
        let report = db
            .seed_default_agent_types()
            .await
            .expect("seed once the name is free");
        assert_eq!(report.inserted, keys(&[BUILDER]), "{report:?}");
        assert_eq!(
            declaration(&db, BUILDER).await,
            Some(shipped(BUILDER).declaration)
        );
    }

    /// A shipped type the user renamed, whose shipped name another type of theirs then took,
    /// is kept and reported by the seed, and its reset is refused naming the renamed row.
    /// Neither row nor the seed record changes.
    #[tokio::test]
    async fn a_renamed_type_whose_name_another_took_is_kept_and_not_reset() {
        let db = seeded().await;
        let mut renamed = shipped(BUILDER).declaration;
        renamed.name = "my-builder".to_owned();
        db.agent_type_upsert(Some(BUILDER), &renamed.stated())
            .await
            .expect("rename");
        let mut theirs = shipped(BUILDER).declaration;
        theirs.naming_rule = "b-{n}".to_owned();
        let other = db
            .agent_type_upsert(None, &theirs.stated())
            .await
            .expect("the user's own type takes the shipped name");
        let renamed_before = raw_row(&db, BUILDER).await.expect("row");
        let other_before = raw_row(&db, &other.id).await.expect("row");
        let record_before = raw_record(&db, BUILDER).await.expect("record");

        let report = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(report.edited_kept, keys(&[BUILDER]), "{report:?}");
        assert_eq!(report.written(), 0, "{report:?}");
        let err = db
            .reset_to_shipped(&reset_id(BUILDER))
            .await
            .expect_err("a renamed shipped type must not be reset");
        assert!(
            matches!(
                &err,
                SettingsError::AgentTypeRenamed { id, name }
                    if id == BUILDER && name == "my-builder"
            ),
            "{err:?}"
        );
        assert_eq!(raw_row(&db, BUILDER).await, Some(renamed_before));
        assert_eq!(raw_row(&db, &other.id).await, Some(other_before));
        assert_eq!(raw_record(&db, BUILDER).await, Some(record_before));
    }

    /// The seed makes the write's own checks on what it ships: a naming rule that does not
    /// parse refuses the file, so does a profile no shipped start profile has, and a lagom
    /// limit that names no ceiling refuses the seed and writes no row and no record, the types
    /// before it in the file included.
    #[tokio::test]
    async fn the_seed_refuses_a_shipped_body_the_write_would_refuse() {
        let bad_rule = parse_shipped(&shipped_with(0, "naming_rule", "{type}-{count}"));
        assert!(
            matches!(&bad_rule, Err(SettingsError::InvalidNamingRule { .. })),
            "{:?}",
            bad_rule.err()
        );
        let unshipped = parse_shipped(&shipped_with(0, "profile", "no-such-profile"));
        assert!(
            matches!(
                &unshipped,
                Err(SettingsError::CorruptRow(m)) if m.contains("no-such-profile")
            ),
            "{:?}",
            unshipped.err()
        );
        let blank = parse_shipped(&shipped_with(0, "name", ""));
        assert!(
            matches!(&blank, Err(SettingsError::InvalidAgentTypeName { .. })),
            "{:?}",
            blank.err()
        );

        let db = with_start_rows().await;
        let last = shipped_agent_types().expect("parses").len() - 1;
        let unknown = parse_shipped(&shipped_with(last, "lagom_limit", "no-such-ceiling"))
            .expect("a lagom limit is checked against the store, not the file");
        let err = db
            .seed_agent_types(unknown)
            .await
            .expect_err("an unknown lagom limit must refuse the seed");
        assert!(
            matches!(
                &err,
                SettingsError::UnknownLagomAsset { name, .. } if name == "no-such-ceiling"
            ),
            "{err:?}"
        );
        let listed = db.agent_type_list(None).await.expect("list");
        assert!(listed.items.is_empty(), "nothing is written");
        for id in ALL {
            assert_eq!(raw_record(&db, id).await, None, "{id} is not recorded");
        }
    }

    /// An id no release shipped is refused as not shipped, also the id of a type the user made.
    #[tokio::test]
    async fn a_reset_of_an_id_never_shipped_is_not_shipped() {
        let db = seeded().await;
        let mut theirs = shipped(BUILDER).declaration;
        theirs.name = "their-type".to_owned();
        let made = db
            .agent_type_upsert(None, &theirs.stated())
            .await
            .expect("a type of the user's");
        for id in ["00000000-0000-4000-8000-000000000000", made.id.as_str()] {
            let named = reset_id(id);
            let err = db.reset_to_shipped(&named).await.expect_err(&named);
            assert!(
                matches!(&err, SettingsError::NotShipped { id } if id == &named),
                "{named}: {err:?}"
            );
        }
        assert_eq!(declaration(&db, &made.id).await, Some(theirs));
    }

    /// A review lists an edited shipped type under this set with both sides, and a reset
    /// clears it; the next seed then reads the row as unedited.
    #[tokio::test]
    async fn the_review_lists_an_edited_shipped_type_and_the_reset_clears_it() {
        let db = seeded().await;
        assert_eq!(reviewed(&db).await, Vec::<String>::new());
        let mut edited = shipped(ORCH).declaration;
        edited.working_folder_rule = "lanes/wt-{name}".to_owned();
        db.agent_type_upsert(Some(ORCH), &edited.stated())
            .await
            .expect("edit");

        let review = db.shipped_differences().await.expect("review");
        let ours: Vec<&ShippedDifference> = review
            .iter()
            .filter(|d| d.set == AGENT_TYPE_SEED_SET)
            .collect();
        let [diff] = ours.as_slice() else {
            panic!("one difference: {review:?}");
        };
        assert_eq!(diff.id, reset_id(ORCH));
        assert_eq!(diff.yours["working_folder_rule"], "lanes/wt-{name}");
        assert_eq!(diff.shipped["working_folder_rule"], "");

        db.reset_to_shipped(&diff.id).await.expect("reset");
        assert_eq!(reviewed(&db).await, Vec::<String>::new());
        assert_eq!(
            declaration(&db, ORCH).await,
            Some(shipped(ORCH).declaration)
        );
        let report = db.seed_default_agent_types().await.expect("re-seed");
        assert_eq!(report, ShippedSeedReport::default(), "{report:?}");
    }
}
