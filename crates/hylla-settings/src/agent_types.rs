//! The `agent_types` repo: each row is one type of agent a user defines.
//!
//! Storage only: nothing starts an agent from a row yet. Hylla makes the id
//! when a type is created and never changes it; a type Hylla ships has a fixed
//! id ([`shipped`]). Whatever names a type stores the id, so a rename breaks
//! nothing.
//!
//! The lagom limit and the start profile are checked in the same transaction
//! as the write, so a type never names a ceiling or a start profile that does
//! not exist. An empty profile names none: a type no launcher starts needs
//! none. An update that keeps the profile its row already holds is not
//! refused, so removing a start profile never locks the types that name it. A
//! naming rule must parse, so every stored type can name an agent. A model must
//! be one word that no program reads as a flag, so it can fill the `{model}`
//! slot of a start line. A refusal writes nothing.

use serde_json::Value as Json;
use time::OffsetDateTime;

use crate::db::{Query, Row, Transaction, TransactionBehavior, Value};
use crate::lagom_assets::lagom_asset_declared_on;
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry, count_returned_with_lock_retry};
use crate::start_rows::start_profile_declared_on;
use crate::util::{self, Listing, list_drained};
use crate::{LagomAsset, NamingRule, SealDriverError, SettingsDb, SettingsError};

#[path = "agent_types_shipped.rs"]
mod shipped;

pub(crate) use shipped::AGENT_TYPE_SEED_SET;

/// The table, named once for the refusal that cites it.
const TABLE: &str = "agent_types";

/// What Hylla does with an agent of a type whose session was cut off, by a
/// crash or a restart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum WhenCutOff {
    /// Hylla brings the agent back by itself. This is the default a person
    /// gets when they give none.
    #[default]
    BringBack,
    /// Hylla offers the agent to the user, who decides.
    Offer,
}

impl WhenCutOff {
    /// On-disk discriminant.
    pub fn as_str(self) -> &'static str {
        match self {
            WhenCutOff::BringBack => "bring_back",
            WhenCutOff::Offer => "offer",
        }
    }

    /// Reads a caller-declared discriminant. `None` is an undeclared spelling,
    /// which a surface owes an invalid-input refusal.
    pub fn declared(raw: &str) -> Option<Self> {
        match raw {
            "bring_back" => Some(WhenCutOff::BringBack),
            "offer" => Some(WhenCutOff::Offer),
            _ => None,
        }
    }

    /// Parses the stored discriminant, failing loudly on any other value. The
    /// error names the column and the id only, so no stored value renders
    /// into it.
    fn parse(raw: &str, id: &str) -> Result<Self, SettingsError> {
        Self::declared(raw).ok_or_else(|| {
            SettingsError::CorruptRow(format!(
                "agent_types.when_cut_off holds an unknown value for agent type {id:?}"
            ))
        })
    }
}

/// What Hylla does with an agent of a type once its work is done: the type's
/// own value, or the board's switch ([`crate::BoardFreshOrKept`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AgentTypeFreshOrKept {
    /// Hylla may end the agent, whatever the board says.
    Fresh,
    /// The agent stays for more work, whatever the board says.
    Kept,
    /// The board's switch decides. This is the default a person gets when
    /// they give none.
    #[default]
    FollowBoard,
}

impl AgentTypeFreshOrKept {
    /// On-disk discriminant.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            AgentTypeFreshOrKept::Fresh => "fresh",
            AgentTypeFreshOrKept::Kept => "kept",
            AgentTypeFreshOrKept::FollowBoard => "follow_board",
        }
    }

    /// Reads a caller-declared discriminant. `None` is an undeclared spelling,
    /// which a surface owes an invalid-input refusal naming the field.
    pub fn declared(raw: &str) -> Option<Self> {
        match raw {
            "fresh" => Some(AgentTypeFreshOrKept::Fresh),
            "kept" => Some(AgentTypeFreshOrKept::Kept),
            "follow_board" => Some(AgentTypeFreshOrKept::FollowBoard),
            _ => None,
        }
    }

    /// Parses the stored discriminant, failing loudly on any other value. The
    /// error names the column and the id only, so no stored value renders
    /// into it.
    fn parse(raw: &str, id: &str) -> Result<Self, SettingsError> {
        Self::declared(raw).ok_or_else(|| {
            SettingsError::CorruptRow(format!(
                "agent_types.fresh_or_kept holds an unknown value for agent type {id:?}"
            ))
        })
    }
}

/// What a person declares for one type of agent, as stored. A write takes
/// [`AgentTypeWrite`], where some fields may be left out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTypeDeclaration {
    /// The name a person finds the type by: unique, not blank, not padded.
    pub name: String,
    /// Constitution names, in the order given.
    pub constitutions: Vec<String>,
    /// The name of a lagom ceiling. It must be declared when the row is written.
    pub lagom_limit: String,
    /// The name of the start profile an agent of this type starts with, or
    /// empty for a type no launcher starts. A write refuses a name no start
    /// profile has, unless an update keeps the name its row already holds.
    pub profile: String,
    /// First-prompt part names, in the order given.
    pub prompt_parts: Vec<String>,
    /// Skill names.
    pub skills: Vec<String>,
    /// How an agent of this type is named: a rule [`crate::NamingRule::parse`]
    /// accepts, stored as written.
    pub naming_rule: String,
    /// The rule for the start folder and what is copied into it, stored as written.
    pub start_folder_rule: String,
    /// The rule for the working folder, stored as written.
    pub working_folder_rule: String,
    /// What Hylla does with an agent of this type whose session was cut off.
    pub when_cut_off: WhenCutOff,
    /// What Hylla does with an agent of this type once its work is done.
    pub fresh_or_kept: AgentTypeFreshOrKept,
    /// The model an agent of this type runs on, such as `claude-fable-5-2`. It fills the
    /// `{model}` slot of the type's start line when the caller gives no model. Empty names
    /// none. A write refuses one that starts with a sign, holds anything but ASCII letters,
    /// digits and `._:/@[]-`, or is over 128 bytes.
    pub model: String,
}

/// A declaration as a write takes it. `when_cut_off`, `fresh_or_kept` and
/// `model` may be left out (`None`): a create then stores the field's default,
/// and an update is refused, since an update replaces every field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTypeWrite {
    /// As [`AgentTypeDeclaration::name`].
    pub name: String,
    /// As [`AgentTypeDeclaration::constitutions`].
    pub constitutions: Vec<String>,
    /// As [`AgentTypeDeclaration::lagom_limit`].
    pub lagom_limit: String,
    /// As [`AgentTypeDeclaration::profile`].
    pub profile: String,
    /// As [`AgentTypeDeclaration::prompt_parts`].
    pub prompt_parts: Vec<String>,
    /// As [`AgentTypeDeclaration::skills`].
    pub skills: Vec<String>,
    /// As [`AgentTypeDeclaration::naming_rule`].
    pub naming_rule: String,
    /// As [`AgentTypeDeclaration::start_folder_rule`].
    pub start_folder_rule: String,
    /// As [`AgentTypeDeclaration::working_folder_rule`].
    pub working_folder_rule: String,
    /// As [`AgentTypeDeclaration::when_cut_off`]; `None` when left out.
    pub when_cut_off: Option<WhenCutOff>,
    /// As [`AgentTypeDeclaration::fresh_or_kept`]; `None` when left out.
    pub fresh_or_kept: Option<AgentTypeFreshOrKept>,
    /// As [`AgentTypeDeclaration::model`]; `None` when left out. A create that leaves it
    /// out stores none.
    pub model: Option<String>,
}

impl AgentTypeDeclaration {
    /// The same declaration as a write that gives every field.
    #[must_use]
    pub fn stated(&self) -> AgentTypeWrite {
        let d = self.clone();
        AgentTypeWrite {
            name: d.name,
            constitutions: d.constitutions,
            lagom_limit: d.lagom_limit,
            profile: d.profile,
            prompt_parts: d.prompt_parts,
            skills: d.skills,
            naming_rule: d.naming_rule,
            start_folder_rule: d.start_folder_rule,
            working_folder_rule: d.working_folder_rule,
            when_cut_off: Some(d.when_cut_off),
            fresh_or_kept: Some(d.fresh_or_kept),
            model: Some(d.model),
        }
    }
}

impl AgentTypeWrite {
    /// The declaration this write stores: a create fills each left-out field
    /// with its default.
    ///
    /// # Errors
    /// [`SettingsError::AgentTypeFieldRequired`] when an update leaves a
    /// field out.
    fn declaration(&self, update: bool) -> Result<AgentTypeDeclaration, SettingsError> {
        let w = self.clone();
        Ok(AgentTypeDeclaration {
            when_cut_off: given(w.when_cut_off, update, "when_cut_off")?,
            fresh_or_kept: given(w.fresh_or_kept, update, "fresh_or_kept")?,
            model: given(w.model, update, "model")?,
            name: w.name,
            constitutions: w.constitutions,
            lagom_limit: w.lagom_limit,
            profile: w.profile,
            prompt_parts: w.prompt_parts,
            skills: w.skills,
            naming_rule: w.naming_rule,
            start_folder_rule: w.start_folder_rule,
            working_folder_rule: w.working_folder_rule,
        })
    }
}

/// A field a write may leave out: what it gave, its default on a create, or a
/// refusal naming `field` on an update.
fn given<T: Default>(
    value: Option<T>,
    update: bool,
    field: &'static str,
) -> Result<T, SettingsError> {
    match (value, update) {
        (Some(given), _) => Ok(given),
        (None, false) => Ok(T::default()),
        (None, true) => Err(SettingsError::AgentTypeFieldRequired { field }),
    }
}

/// One stored agent type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTypeRow {
    /// The id Hylla made at create. It never changes.
    pub id: String,
    /// What the person declared.
    pub declaration: AgentTypeDeclaration,
    /// When the row was created (UTC).
    pub created_at: OffsetDateTime,
    /// When the row was last written (UTC).
    pub updated_at: OffsetDateTime,
}

/// One agent type, found by its id or by its name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AgentTypeKey<'a> {
    /// The id Hylla made at create.
    Id(&'a str),
    /// The name a person finds the type by.
    Name(&'a str),
}

impl AgentTypeKey<'_> {
    /// The column the key matches and the value it matches there.
    fn column(self) -> (&'static str, String) {
        match self {
            Self::Id(id) => ("uuid", id.to_owned()),
            Self::Name(name) => ("name", name.to_owned()),
        }
    }
}

/// The `SELECT` column list, in the order [`row_to_agent_type`] reads.
const COLUMNS: &str = "uuid, name, constitutions, lagom_limit, profile, prompt_parts, skills, \
     naming_rule, start_folder_rule, working_folder_rule, when_cut_off, fresh_or_kept, model, \
     created_at, updated_at";

/// Binds [`declared_params`] as `?1..?12` and the time as `?13`. The caller
/// appends `RETURNING` [`COLUMNS`].
const INSERT_SQL: &str = "INSERT INTO agent_types (
        name, constitutions, lagom_limit, profile, prompt_parts, skills,
        naming_rule, start_folder_rule, working_folder_rule, when_cut_off,
        fresh_or_kept, model, created_at, updated_at
     ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?13)";

/// Binds [`declared_params`] as `?1..?12`, the time as `?13` and the id as `?14`.
/// The caller appends `RETURNING` [`COLUMNS`]; no row comes back when no type
/// has the id.
const UPDATE_SQL: &str = "UPDATE agent_types SET
        name = ?1, constitutions = ?2, lagom_limit = ?3, profile = ?4,
        prompt_parts = ?5, skills = ?6, naming_rule = ?7,
        start_folder_rule = ?8, working_folder_rule = ?9, when_cut_off = ?10,
        fresh_or_kept = ?11, model = ?12, updated_at = ?13
     WHERE uuid = ?14";

impl SettingsDb {
    /// Creates a type when `id` is `None`, and makes its id. Otherwise replaces
    /// the declaration of the type `id` names, keeping its id and `created_at`.
    /// A create that leaves out `when_cut_off` stores [`WhenCutOff::default`],
    /// one that leaves out `fresh_or_kept` stores
    /// [`AgentTypeFreshOrKept::default`], and one that leaves out `model` stores
    /// none.
    ///
    /// # Errors
    /// [`SettingsError::InvalidAgentTypeName`] for a blank or padded name;
    /// [`SettingsError::InvalidNamingRule`] when `naming_rule` does not parse;
    /// [`SettingsError::AgentTypeFieldRequired`] for an update that leaves out
    /// `when_cut_off`, `fresh_or_kept` or `model`, since an update replaces every
    /// field; [`SettingsError::InvalidAgentTypeModel`] for a model that is no
    /// model name (see [`AgentTypeDeclaration::model`]);
    /// [`SettingsError::UnknownLagomAsset`] when `lagom_limit` names no declared
    /// ceiling; [`SettingsError::UnknownStartProfile`] when `profile` is not
    /// empty, names no start profile, and is not the one the row holds;
    /// [`SettingsError::AgentTypeNameTaken`] when another type has the
    /// name; [`SettingsError::AgentTypeNotFound`] when no type has `id`; JSON,
    /// timestamp, contention or driver failures. A refusal writes nothing.
    pub async fn agent_type_upsert(
        &self,
        id: Option<&str>,
        declaration: &AgentTypeWrite,
    ) -> Result<AgentTypeRow, SettingsError> {
        check_name(&declaration.name)?;
        check_naming_rule(&declaration.naming_rule)?;
        let declaration = declaration.declaration(id.is_some())?;
        check_model(&declaration.model)?;
        let now = util::now_rfc3339()?;
        let id = id.map(str::to_owned);
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if !lagom_asset_declared_on(&tx, LagomAsset::Policy, &declaration.lagom_limit)? {
                    return Err(SettingsError::UnknownLagomAsset {
                        kind: LagomAsset::Policy,
                        table: TABLE,
                        column: "lagom_limit",
                        name: declaration.lagom_limit.clone(),
                    });
                }
                check_start_profile(&tx, id.as_deref(), &declaration.profile)?;
                // The prompt parts are stored, not checked: ticket B8 adds the check.
                // The constitutions are stored, not checked: the constitutions sync adds the check.
                // The skills are stored, not checked: the folders contract adds the check.
                // The two folder rules are stored as written: the folders contract interprets them.
                let holder = holder_of(&tx, &declaration.name)?;
                if holder.is_some() && holder.as_deref() != id.as_deref() {
                    return Err(SettingsError::AgentTypeNameTaken {
                        name: declaration.name.clone(),
                    });
                }
                let mut params = declared_params(&declaration)?;
                params.push(Value::Text(now));
                let sql = match &id {
                    Some(id) => {
                        params.push(Value::Text(id.clone()));
                        UPDATE_SQL
                    }
                    None => INSERT_SQL,
                };
                // The row comes back from the write itself, inside its
                // transaction: a read after the commit could miss a row that
                // another writer deleted in between.
                let mut rows = tx
                    .query(&format!("{sql} RETURNING {COLUMNS}"), params)
                    .seal()?;
                let Some(row) = rows.next() else {
                    // Only an update returns no row: an insert always writes one.
                    return Err(SettingsError::AgentTypeNotFound {
                        id: id.unwrap_or_default(),
                    });
                };
                let written = row_to_agent_type(&row)?;
                commit_with_lock_retry(tx)?;
                Ok(written)
            })
            .await
    }

    /// The type with id `id`; a miss is `Ok(None)`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn agent_type_get(&self, id: &str) -> Result<Option<AgentTypeRow>, SettingsError> {
        self.agent_type_where("uuid", id).await
    }

    /// The type named `name`; a miss is `Ok(None)`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn agent_type_get_by_name(
        &self,
        name: &str,
    ) -> Result<Option<AgentTypeRow>, SettingsError> {
        self.agent_type_where("name", name).await
    }

    /// Lists types ordered by name, drained, or truncated and reported.
    ///
    /// # Errors
    /// Contention past the budget, reconstruction, or driver failures.
    pub async fn agent_type_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<AgentTypeRow>, SettingsError> {
        list_drained(
            self.conn(),
            &format!("SELECT {COLUMNS} FROM agent_types ORDER BY name"),
            limit,
            row_to_agent_type,
        )
        .await
    }

    /// Deletes the type with id `id`; `Ok(false)` when none was stored.
    ///
    /// # Errors
    /// Contention past the budget or driver failures.
    pub async fn agent_type_delete(&self, id: &str) -> Result<bool, SettingsError> {
        // What a delete does once a card or a living agent names the type: ticket A7 decides.
        let params = vec![Value::Text(id.to_owned())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM agent_types WHERE uuid = ?1 RETURNING uuid",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// The type whose `column` equals `value`.
    async fn agent_type_where(
        &self,
        column: &'static str,
        value: &str,
    ) -> Result<Option<AgentTypeRow>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {COLUMNS} FROM agent_types WHERE {column} = ?1"),
                [Value::Text(value.to_owned())],
            )
            .await
            .seal()?;
        rows.next().map(|row| row_to_agent_type(&row)).transpose()
    }
}

/// The type `key` finds, read in the caller's transaction; a miss is `None`.
pub(crate) fn agent_type_on(
    tx: &Transaction,
    key: AgentTypeKey<'_>,
) -> Result<Option<AgentTypeRow>, SettingsError> {
    let (column, value) = key.column();
    let mut rows = tx
        .query(
            &format!("SELECT {COLUMNS} FROM agent_types WHERE {column} = ?1"),
            [Value::Text(value)],
        )
        .seal()?;
    rows.next().map(|row| row_to_agent_type(&row)).transpose()
}

/// Refuses a name that is blank, or not identical to its trimmed form: a
/// padded name would be an entry nobody finds by the name they wrote.
fn check_name(name: &str) -> Result<(), SettingsError> {
    if name.trim().is_empty() {
        return Err(SettingsError::InvalidAgentTypeName { reason: "blank" });
    }
    if name != name.trim() {
        return Err(SettingsError::InvalidAgentTypeName {
            reason: "leading or trailing whitespace",
        });
    }
    Ok(())
}

/// Refuses a profile that is not empty and names no start profile, read in the
/// writer's transaction. An update of the type `id` that keeps the profile its
/// row holds passes, so a removed start profile does not lock the type.
fn check_start_profile(
    tx: &Transaction,
    id: Option<&str>,
    profile: &str,
) -> Result<(), SettingsError> {
    if profile.is_empty() || start_profile_declared_on(tx, profile)? {
        return Ok(());
    }
    let kept = match id {
        Some(id) => stored_profile(tx, id)?.as_deref() == Some(profile),
        None => false,
    };
    if kept {
        return Ok(());
    }
    Err(SettingsError::UnknownStartProfile {
        name: profile.to_owned(),
    })
}

/// The profile the type `id` holds, read in the caller's transaction; `None`
/// when no type has `id`.
fn stored_profile(tx: &Transaction, id: &str) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT profile FROM agent_types WHERE uuid = ?1",
            [Value::Text(id.to_owned())],
        )
        .seal()?;
    match rows.next() {
        Some(row) => Ok(Some(row.get::<String>(0).seal()?)),
        None => Ok(None),
    }
}

/// The most bytes a model name holds.
const MODEL_NAME_LIMIT: usize = 128;

/// The signs a model name may hold beside ASCII letters and digits.
const MODEL_NAME_SIGNS: &str = "._:/@[]-";

/// Refuses a model a start line cannot carry as the one value of its flag. A
/// model name starts with an ASCII letter or digit, so the program never reads
/// it as a flag; it holds only ASCII letters, digits and `._:/@[]-`, so it
/// stays one word as a person types the line; and it is at most 128 bytes. An
/// empty model names none.
fn check_model(model: &str) -> Result<(), SettingsError> {
    match model_fault(model) {
        Some(reason) => Err(SettingsError::InvalidAgentTypeModel { reason }),
        None => Ok(()),
    }
}

/// Which part of the model rule [`check_model`] states `model` breaks; `None` when it keeps
/// it. A start profile's default model and a launch's own model keep the same rule.
pub(crate) fn model_fault(model: &str) -> Option<&'static str> {
    if model.is_empty() {
        return None;
    }
    if model.starts_with('-') {
        return Some("starts with a dash");
    }
    if !model.starts_with(|c: char| c.is_ascii_alphanumeric()) {
        return Some("does not start with a letter or a digit");
    }
    if !model
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || MODEL_NAME_SIGNS.contains(c))
    {
        return Some("holds a character that is no ASCII letter, digit or one of ._:/@[]-");
    }
    if model.len() > MODEL_NAME_LIMIT {
        return Some("is longer than 128 bytes");
    }
    None
}

/// Refuses a naming rule that does not parse, so every stored rule can name
/// an agent.
fn check_naming_rule(raw: &str) -> Result<(), SettingsError> {
    NamingRule::parse(raw).map_err(|reason| SettingsError::InvalidNamingRule {
        field: "naming_rule",
        reason,
    })?;
    Ok(())
}

/// The id of the type that has `name`, read in the writer's transaction.
fn holder_of(tx: &Transaction, name: &str) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT uuid FROM agent_types WHERE name = ?1",
            [Value::Text(name.to_owned())],
        )
        .seal()?;
    match rows.next() {
        Some(row) => Ok(Some(row.get::<String>(0).seal()?)),
        None => Ok(None),
    }
}

/// The name of every agent type whose lagom limit names the ceiling `name`,
/// ascending, read in the caller's transaction.
pub(crate) fn agent_types_naming_ceiling(
    tx: &Transaction,
    name: &str,
) -> Result<Vec<String>, SettingsError> {
    tx.query(
        "SELECT name FROM agent_types WHERE lagom_limit = ?1 ORDER BY name",
        [Value::Text(name.to_owned())],
    )
    .seal()?
    .map(|row| row.get::<String>(0).seal())
    .collect()
}

/// The name of every agent type whose start profile is `name`, ascending, read in the
/// caller's transaction.
pub(crate) fn agent_types_naming_profile(
    tx: &Transaction,
    name: &str,
) -> Result<Vec<String>, SettingsError> {
    tx.query(
        "SELECT name FROM agent_types WHERE profile = ?1 ORDER BY name",
        [Value::Text(name.to_owned())],
    )
    .seal()?
    .map(|row| row.get::<String>(0).seal())
    .collect()
}

/// The declared columns as `?1..?12`, in the order of [`INSERT_SQL`].
fn declared_params(d: &AgentTypeDeclaration) -> Result<Vec<Value>, SettingsError> {
    Ok(vec![
        Value::Text(d.name.clone()),
        Value::Text(serde_json::to_string(&d.constitutions)?),
        Value::Text(d.lagom_limit.clone()),
        Value::Text(d.profile.clone()),
        Value::Text(serde_json::to_string(&d.prompt_parts)?),
        Value::Text(serde_json::to_string(&d.skills)?),
        Value::Text(d.naming_rule.clone()),
        Value::Text(d.start_folder_rule.clone()),
        Value::Text(d.working_folder_rule.clone()),
        Value::Text(d.when_cut_off.as_str().to_owned()),
        Value::Text(d.fresh_or_kept.as_str().to_owned()),
        Value::Text(d.model.clone()),
    ])
}

/// Reconstructs an [`AgentTypeRow`] from a [`COLUMNS`]-shaped row.
fn row_to_agent_type(row: &Row) -> Result<AgentTypeRow, SettingsError> {
    let id: String = row.get(0).seal()?;
    let name: String = row.get(1).seal()?;
    let constitutions: String = row.get(2).seal()?;
    let lagom_limit: String = row.get(3).seal()?;
    let profile: String = row.get(4).seal()?;
    let prompt_parts: String = row.get(5).seal()?;
    let skills: String = row.get(6).seal()?;
    let naming_rule: String = row.get(7).seal()?;
    let start_folder_rule: String = row.get(8).seal()?;
    let working_folder_rule: String = row.get(9).seal()?;
    let when_cut_off: String = row.get(10).seal()?;
    let fresh_or_kept: String = row.get(11).seal()?;
    let model: String = row.get(12).seal()?;
    let created_at: String = row.get(13).seal()?;
    let updated_at: String = row.get(14).seal()?;
    Ok(AgentTypeRow {
        declaration: AgentTypeDeclaration {
            constitutions: names(&constitutions, "constitutions", &id)?,
            prompt_parts: names(&prompt_parts, "prompt_parts", &id)?,
            skills: names(&skills, "skills", &id)?,
            name,
            lagom_limit,
            profile,
            naming_rule,
            start_folder_rule,
            working_folder_rule,
            when_cut_off: WhenCutOff::parse(&when_cut_off, &id)?,
            fresh_or_kept: AgentTypeFreshOrKept::parse(&fresh_or_kept, &id)?,
            model,
        },
        created_at: util::parse_rfc3339(&created_at)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
        id,
    })
}

/// Decodes a stored JSON array of names, naming only the column and the id on
/// failure, so no stored value renders into an error.
fn names(raw: &str, column: &str, id: &str) -> Result<Vec<String>, SettingsError> {
    let Ok(Json::Array(items)) = serde_json::from_str::<Json>(raw) else {
        return Err(SettingsError::CorruptRow(format!(
            "agent_types.{column} is not a JSON array for agent type {id:?}"
        )));
    };
    items
        .into_iter()
        .map(|item| match item {
            Json::String(s) => Ok(s),
            _ => Err(SettingsError::CorruptRow(format!(
                "agent_types.{column} holds a non-string element for agent type {id:?}"
            ))),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::{NamingRuleError, ProfileName, readable_name_from_stored};

    /// An in-memory store holding the shipped start profiles, so the profile
    /// [`every_field`] names exists.
    async fn opened() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_start_rows()
            .await
            .expect("seed the start rows");
        db
    }

    /// A declaration whose every field holds a distinct value, so a read that
    /// crossed two fields shows.
    fn every_field(name: &str) -> AgentTypeDeclaration {
        AgentTypeDeclaration {
            name: name.to_owned(),
            constitutions: vec!["shared".to_owned(), "build-rules".to_owned()],
            lagom_limit: "builder".to_owned(),
            profile: "claude-code".to_owned(),
            prompt_parts: vec!["role".to_owned(), "card".to_owned()],
            skills: vec!["build".to_owned(), "test".to_owned()],
            naming_rule: "builder-{n}".to_owned(),
            start_folder_rule: "copy the ignored files from main".to_owned(),
            working_folder_rule: "lanes/wt-{name}".to_owned(),
            when_cut_off: WhenCutOff::Offer,
            fresh_or_kept: AgentTypeFreshOrKept::Kept,
            model: "claude-opus-5-5".to_owned(),
        }
    }

    /// A create that leaves out `fresh_or_kept` stores follow the board; an
    /// update that leaves it out is refused naming the field and writes
    /// nothing; the same update giving it is the control.
    #[tokio::test]
    async fn fresh_or_kept_defaults_to_follow_the_board_and_an_update_must_give_it() {
        let db = opened().await;
        let mut declared = every_field("plain-type").stated();
        declared.fresh_or_kept = None;
        let created = db.agent_type_upsert(None, &declared).await.expect("create");
        assert_eq!(
            created.declaration.fresh_or_kept,
            AgentTypeFreshOrKept::FollowBoard
        );
        let read = db
            .agent_type_get(&created.id)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(read, created);

        declared.name = "plain-renamed".to_owned();
        let err = db
            .agent_type_upsert(Some(&created.id), &declared)
            .await
            .expect_err("an update without fresh_or_kept must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::AgentTypeFieldRequired {
                    field: "fresh_or_kept"
                }
            ),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        assert_eq!(
            db.agent_type_get(&created.id).await.expect("get"),
            Some(created.clone()),
            "a refused update wrote"
        );

        declared.fresh_or_kept = Some(AgentTypeFreshOrKept::Fresh);
        let updated = db
            .agent_type_upsert(Some(&created.id), &declared)
            .await
            .expect("control: the same update giving the field");
        assert_eq!(updated.declaration.name, "plain-renamed");
        assert_eq!(
            updated.declaration.fresh_or_kept,
            AgentTypeFreshOrKept::Fresh
        );
    }

    /// A create that leaves out `when_cut_off` stores the default, bring back,
    /// and an update from offer to bring back is kept.
    #[tokio::test]
    async fn when_cut_off_defaults_to_bring_back_and_an_update_is_kept() {
        let db = opened().await;
        let mut declared = every_field("default-type").stated();
        declared.when_cut_off = None;
        let created = db.agent_type_upsert(None, &declared).await.expect("create");
        let read = db
            .agent_type_get(&created.id)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(read.declaration.when_cut_off, WhenCutOff::BringBack);

        let offered = every_field("offer-type");
        let created = db
            .agent_type_upsert(None, &offered.stated())
            .await
            .expect("create offer");
        assert_eq!(created.declaration.when_cut_off, WhenCutOff::Offer);
        let mut back = offered;
        back.when_cut_off = WhenCutOff::BringBack;
        db.agent_type_upsert(Some(&created.id), &back.stated())
            .await
            .expect("update");
        let read = db
            .agent_type_get(&created.id)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(read.declaration.when_cut_off, WhenCutOff::BringBack);
    }

    /// An update that leaves out `when_cut_off` is refused naming the field,
    /// as the caller's own declaration, and the stored `offer` stays. The
    /// same update giving `offer` is the control, so the left-out field alone
    /// causes the refusal.
    #[tokio::test]
    async fn an_update_that_leaves_out_when_cut_off_is_refused_and_writes_nothing() {
        let db = opened().await;
        let offered = every_field("offer-type");
        let created = db
            .agent_type_upsert(None, &offered.stated())
            .await
            .expect("create offer");

        let mut left_out = every_field("offer-renamed").stated();
        left_out.when_cut_off = None;
        let err = db
            .agent_type_upsert(Some(&created.id), &left_out)
            .await
            .expect_err("an update without when_cut_off must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::AgentTypeFieldRequired {
                    field: "when_cut_off"
                }
            ),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        assert!(err.to_string().contains("when_cut_off"), "{err}");
        let read = db
            .agent_type_get(&created.id)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(read, created, "a refused update wrote");
        assert_eq!(read.declaration.when_cut_off, WhenCutOff::Offer);

        left_out.when_cut_off = Some(WhenCutOff::Offer);
        let updated = db
            .agent_type_upsert(Some(&created.id), &left_out)
            .await
            .expect("control: the same update giving the field");
        assert_eq!(updated.declaration.name, "offer-renamed");
        assert_eq!(updated.declaration.when_cut_off, WhenCutOff::Offer);
    }

    /// Every field survives create, both reads, the list and an update; a
    /// rename keeps the id and `created_at`; a delete leaves nothing to read.
    #[tokio::test]
    async fn an_agent_type_with_every_field_round_trips() {
        let db = opened().await;
        let declared = every_field("builder-type");
        let created = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("create");
        assert_eq!(created.declaration, declared);
        assert_eq!(created.id.len(), 36, "a uuid: {}", created.id);
        assert_eq!(
            db.agent_type_get(&created.id).await.expect("get"),
            Some(created.clone())
        );
        assert_eq!(
            db.agent_type_get_by_name("builder-type")
                .await
                .expect("get by name"),
            Some(created.clone())
        );
        let listed = db.agent_type_list(None).await.expect("list");
        assert_eq!(listed.items, vec![created.clone()]);
        assert!(!listed.truncated);

        let mut renamed = every_field("builder-renamed");
        renamed.skills = vec!["review".to_owned()];
        let updated = db
            .agent_type_upsert(Some(&created.id), &renamed.stated())
            .await
            .expect("update");
        assert_eq!(updated.id, created.id, "a rename keeps the id");
        assert_eq!(updated.created_at, created.created_at);
        assert_eq!(updated.declaration, renamed);
        assert_eq!(
            db.agent_type_get_by_name("builder-type")
                .await
                .expect("get by old name"),
            None
        );
        assert_eq!(db.agent_type_list(None).await.expect("list").items.len(), 1);

        assert!(db.agent_type_delete(&created.id).await.expect("delete"));
        assert_eq!(db.agent_type_get(&created.id).await.expect("get"), None);
        assert!(
            !db.agent_type_delete(&created.id)
                .await
                .expect("second delete"),
            "absence is Ok(false)"
        );
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty()
        );
    }

    /// A lagom limit that names no ceiling is refused as the caller's own
    /// declaration, names the ceiling, and writes nothing. The same entry with a
    /// shipped ceiling is the control, so the name alone causes the refusal.
    #[tokio::test]
    async fn an_unknown_lagom_limit_is_refused_and_writes_nothing() {
        let db = opened().await;
        let mut declared = every_field("researcher-type");
        declared.lagom_limit = "no-such-ceiling".to_owned();
        let err = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect_err("an undeclared ceiling must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::UnknownLagomAsset {
                    kind: LagomAsset::Policy,
                    table: "agent_types",
                    column: "lagom_limit",
                    name,
                } if name == "no-such-ceiling"
            ),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        assert!(err.to_string().contains("no-such-ceiling"), "{err}");
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );

        declared.lagom_limit = "builder".to_owned();
        db.agent_type_upsert(None, &declared.stated())
            .await
            .expect("a shipped ceiling is declared");
        assert_eq!(db.agent_type_list(None).await.expect("list").items.len(), 1);
    }

    /// A profile that names no start profile is refused as the caller's own
    /// declaration, names the profile, and writes nothing, at a create and at
    /// an update. The controls: the same entry naming the shipped
    /// `claude-code` profile is saved, and so is an empty profile; on a store
    /// with no start rows, `claude-code` is refused too, so the store decides.
    #[tokio::test]
    async fn an_unknown_start_profile_is_refused_and_writes_nothing() {
        let db = opened().await;
        let mut declared = every_field("profile-type");
        declared.profile = "no-such-profile".to_owned();
        let err = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect_err("an unknown start profile must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::UnknownStartProfile { name } if name == "no-such-profile"
            ),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        assert!(err.to_string().contains("no-such-profile"), "{err}");
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );

        declared.profile = "claude-code".to_owned();
        let created = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("control: a shipped start profile exists");
        assert_eq!(created.declaration.profile, "claude-code");

        let mut unknown = declared.clone();
        unknown.profile = "no-such-profile".to_owned();
        let err = db
            .agent_type_upsert(Some(&created.id), &unknown.stated())
            .await
            .expect_err("an update to an unknown start profile must refuse");
        assert!(
            matches!(&err, SettingsError::UnknownStartProfile { .. }),
            "{err:?}"
        );
        assert_eq!(
            db.agent_type_get(&created.id).await.expect("get"),
            Some(created.clone()),
            "a refused update wrote"
        );

        let mut empty = declared;
        empty.profile = String::new();
        let updated = db
            .agent_type_upsert(Some(&created.id), &empty.stated())
            .await
            .expect("control: an empty profile names none");
        assert_eq!(updated.declaration.profile, "");

        let bare = SettingsDb::open_in_memory().await.expect("open");
        let err = bare
            .agent_type_upsert(None, &every_field("bare-type").stated())
            .await
            .expect_err("a store without the start rows has no claude-code profile");
        assert!(
            matches!(
                &err,
                SettingsError::UnknownStartProfile { name } if name == "claude-code"
            ),
            "{err:?}"
        );
    }

    /// A type whose start profile was removed after it was saved can still be
    /// edited while it keeps that profile, so the removal does not lock it.
    /// The controls: a move to another profile no start profile has is still
    /// refused, and so is a new type naming the removed profile.
    #[tokio::test]
    async fn an_edit_that_keeps_a_removed_start_profile_is_saved() {
        let db = opened().await;
        let declared = every_field("kept-profile-type");
        let created = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("create naming claude-code");
        let claude_code = ProfileName::parse("claude-code").expect("a profile name");
        let removed = db
            .start_profile_delete(&claude_code)
            .await
            .expect("delete the start profile");
        assert!(removed, "the start profile was stored");

        let mut edited = declared;
        edited.skills = vec!["research-and-debate".to_owned()];
        let updated = db
            .agent_type_upsert(Some(&created.id), &edited.stated())
            .await
            .expect("an edit that keeps the stored profile is saved");
        assert_eq!(updated.declaration, edited);

        let mut moved = edited;
        moved.profile = "no-such-profile".to_owned();
        let err = db
            .agent_type_upsert(Some(&created.id), &moved.stated())
            .await
            .expect_err("a move to an unknown start profile must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::UnknownStartProfile { name } if name == "no-such-profile"
            ),
            "{err:?}"
        );
        assert_eq!(
            db.agent_type_get(&created.id).await.expect("get"),
            Some(updated),
            "a refused update wrote"
        );

        let err = db
            .agent_type_upsert(None, &every_field("new-type").stated())
            .await
            .expect_err("a create naming the removed profile must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::UnknownStartProfile { name } if name == "claude-code"
            ),
            "{err:?}"
        );
    }

    /// The prompt parts, constitutions and skills are stored, not checked:
    /// names that match nothing are accepted as written.
    #[tokio::test]
    async fn unchecked_names_are_stored_as_written() {
        let db = opened().await;
        let mut declared = every_field("loose-type");
        declared.prompt_parts = vec!["no-such-part".to_owned()];
        declared.constitutions = vec!["no-such-constitution".to_owned()];
        declared.skills = vec!["no-such-skill".to_owned()];
        let row = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("unchecked names are stored");
        assert_eq!(row.declaration, declared);
    }

    /// A taken name, a blank or padded name and an unknown id are each refused
    /// with their own typed error, and none writes a row. An update that keeps
    /// its own name is the control for the taken-name rule.
    #[tokio::test]
    async fn a_taken_name_a_blank_name_and_an_unknown_id_are_refused() {
        let db = opened().await;
        let first = db
            .agent_type_upsert(None, &every_field("builder-type").stated())
            .await
            .expect("first");
        let other = db
            .agent_type_upsert(None, &every_field("other-type").stated())
            .await
            .expect("second");

        let err = db
            .agent_type_upsert(None, &every_field("builder-type").stated())
            .await
            .expect_err("a second create with a taken name must refuse");
        assert!(
            matches!(&err, SettingsError::AgentTypeNameTaken { name } if name == "builder-type"),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        let err = db
            .agent_type_upsert(Some(&other.id), &every_field("builder-type").stated())
            .await
            .expect_err("a rename onto a taken name must refuse");
        assert!(
            matches!(&err, SettingsError::AgentTypeNameTaken { .. }),
            "{err:?}"
        );
        db.agent_type_upsert(Some(&first.id), &every_field("builder-type").stated())
            .await
            .expect("an update keeping its own name is no clash");

        for bad in ["", " ", "\t", " padded", "padded\n"] {
            let err = db
                .agent_type_upsert(None, &every_field(bad).stated())
                .await
                .expect_err("must refuse");
            assert!(
                matches!(err, SettingsError::InvalidAgentTypeName { .. }),
                "{bad:?}: {err:?}"
            );
            assert!(err.is_declaration_refusal(), "{err:?}");
        }

        let unknown = "00000000-0000-4000-8000-000000000000";
        let err = db
            .agent_type_upsert(Some(unknown), &every_field("fresh-name").stated())
            .await
            .expect_err("an unknown id must refuse");
        assert!(
            matches!(&err, SettingsError::AgentTypeNotFound { id } if id == unknown),
            "{err:?}"
        );

        let listed = db.agent_type_list(None).await.expect("list");
        let names: Vec<&str> = listed
            .items
            .iter()
            .map(|row| row.declaration.name.as_str())
            .collect();
        assert_eq!(
            names,
            ["builder-type", "other-type"],
            "a refusal wrote a row"
        );
    }

    /// A rule with an unknown slot is refused as the caller's own declaration,
    /// naming the field and the slot, and nothing is written.
    #[tokio::test]
    async fn agent_name_save_a_type_with_an_unknown_slot_is_refused_and_writes_nothing() {
        let db = opened().await;
        let mut declared = every_field("slot-type");
        declared.naming_rule = "{type}-{count}".to_owned();
        let err = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect_err("an unknown slot must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::InvalidNamingRule {
                    field: "naming_rule",
                    reason: NamingRuleError::UnknownSlot { slot },
                } if slot == "count"
            ),
            "{err:?}"
        );
        assert!(err.is_declaration_refusal(), "{err:?}");
        assert!(err.to_string().contains("naming_rule"), "{err}");
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );
    }

    /// A good rule is saved as written, and the stored rule names an agent.
    #[tokio::test]
    async fn agent_name_save_a_type_with_a_good_rule_is_saved() {
        let db = opened().await;
        let mut declared = every_field("good-type");
        declared.naming_rule = "{type}-{n}".to_owned();
        let created = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("a good rule is saved");
        let read = db
            .agent_type_get(&created.id)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(read.declaration, declared);
        assert_eq!(
            readable_name_from_stored(
                &read.declaration.naming_rule,
                &read.declaration.name,
                &BTreeSet::new(),
            ),
            Ok("good-type-1".to_owned())
        );
    }

    /// An update to a rule that does not parse is refused and the stored row
    /// stays as it was.
    #[tokio::test]
    async fn agent_name_save_an_update_to_a_bad_rule_is_refused_and_the_row_stays() {
        let db = opened().await;
        let created = db
            .agent_type_upsert(None, &every_field("kept-rule-type").stated())
            .await
            .expect("create");
        let mut bad = every_field("kept-rule-type");
        bad.naming_rule = "{type}-{n".to_owned();
        let err = db
            .agent_type_upsert(Some(&created.id), &bad.stated())
            .await
            .expect_err("a bad rule must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::InvalidNamingRule {
                    field: "naming_rule",
                    reason: NamingRuleError::UnclosedBrace { at: 7 },
                }
            ),
            "{err:?}"
        );
        assert_eq!(
            db.agent_type_get(&created.id).await.expect("get"),
            Some(created),
            "a refused update wrote"
        );
    }

    /// A model that starts with a dash is refused at the write as the caller's own
    /// declaration, naming the field and not the model, and writes nothing; so is one
    /// that starts with another sign, holds a space or a sign outside the rule, or is
    /// longer than 128 bytes. The controls: the same type with a plain model is stored and
    /// read back, and an update to an empty model is stored.
    ///
    /// Red: in `model_fault`, change `if model.starts_with('-') {` to `if false {`.
    #[tokio::test]
    async fn a_model_starting_with_a_dash_is_refused_at_the_write() {
        let db = opened().await;
        let long = "m".repeat(129);
        for bad in [
            "--model",
            "-x",
            ".hidden",
            "claude opus",
            "claude\tfable",
            "claude;opus",
            long.as_str(),
        ] {
            let mut declared = every_field("dash-type");
            declared.model = bad.to_owned();
            let err = db
                .agent_type_upsert(None, &declared.stated())
                .await
                .expect_err("a model that is no plain word must refuse");
            assert!(
                matches!(&err, SettingsError::InvalidAgentTypeModel { .. }),
                "{bad:?}: {err:?}"
            );
            assert!(err.is_declaration_refusal(), "{err:?}");
            assert!(err.to_string().contains("model"), "{err}");
            assert!(!err.to_string().contains(bad), "{err}");
        }
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty(),
            "a refused entry wrote a row"
        );

        let declared = every_field("dash-type");
        let created = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("control: a plain model is stored");
        let read = db
            .agent_type_get(&created.id)
            .await
            .expect("get")
            .expect("row");
        assert_eq!(read.declaration.model, "claude-opus-5-5");
        let mut none = declared;
        none.model = String::new();
        let updated = db
            .agent_type_upsert(Some(&created.id), &none.stated())
            .await
            .expect("control: an empty model names none");
        assert_eq!(updated.declaration.model, "");
    }

    /// A create that leaves out `model` stores none; an update that leaves it out is refused
    /// naming the field and writes nothing. The same update giving the model is the control.
    ///
    /// Red: in `AgentTypeWrite::declaration`, change
    /// `model: given(w.model, update, "model")?,` to `model: w.model.unwrap_or_default(),`.
    #[tokio::test]
    async fn a_model_left_out_is_none_on_a_create_and_refused_on_an_update() {
        let db = opened().await;
        let mut declared = every_field("unnamed-model").stated();
        declared.model = None;
        let created = db.agent_type_upsert(None, &declared).await.expect("create");
        assert_eq!(created.declaration.model, "");

        let err = db
            .agent_type_upsert(Some(&created.id), &declared)
            .await
            .expect_err("an update without model must refuse");
        assert!(
            matches!(
                &err,
                SettingsError::AgentTypeFieldRequired { field: "model" }
            ),
            "{err:?}"
        );
        assert_eq!(
            db.agent_type_get(&created.id).await.expect("get"),
            Some(created.clone()),
            "a refused update wrote"
        );

        declared.model = Some("claude-fable-5-2".to_owned());
        let updated = db
            .agent_type_upsert(Some(&created.id), &declared)
            .await
            .expect("control: the same update giving the model");
        assert_eq!(updated.declaration.model, "claude-fable-5-2");
    }

    /// A database opened fresh has the table, empty.
    #[tokio::test]
    async fn a_fresh_database_has_the_table() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut rows = db
            .conn()
            .query(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name = 'agent_types'",
                (),
            )
            .await
            .expect("query");
        assert!(rows.next().is_some(), "agent_types was not created");
        assert!(
            db.agent_type_list(None)
                .await
                .expect("list")
                .items
                .is_empty()
        );
    }
}
