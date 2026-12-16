//! The lagom ceilings and builtin-tool deny sets that agent routes name.
//!
//! Each is one `settings` row holding the whole document, keyed
//! `lagom.policy.<name>` or `deny_set.<name>`. The defaults ship as definitions
//! compiled into this crate. A name with no row resolves to its shipped
//! definition, so an install that never changed a default follows each release,
//! and a reset is a delete.
//!
//! One rule serves every door: a write is parsed and checked exactly as a read
//! is, and a refusal writes nothing. Nothing here reads a file, and lagom holds
//! no state of its own — Hylla hands it the resolved policy at spawn.

use std::cell::RefCell;
use std::collections::BTreeMap;

use lagom_core::{Policy, Presence};
use serde::de::{DeserializeSeed, Deserializer, MapAccess, SeqAccess, Visitor};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value as Json};

use crate::agent_types::agent_types_naming_ceiling;
use crate::{
    SealDriverError, SettingsDb, SettingsError,
    db::{Query, Transaction, Value},
    migrate::{begin_migration_tx, commit_migration_tx},
};

/// Key prefix of a lagom ceiling row: `lagom.policy.<name>`.
pub const LAGOM_POLICY_PREFIX: &str = "lagom.policy.";

/// Key prefix of a builtin-tool deny-set row: `deny_set.<name>`.
pub const DENY_SET_PREFIX: &str = "deny_set.";

const SEED_LAGOM_POLICIES: &str = include_str!("../seed/lagom_policies.json");
const SEED_DENY_SETS: &str = include_str!("../seed/deny_sets.json");

/// Which of the two documents a name refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LagomAsset {
    /// A sealed lagom ceiling: which Hylla MCP tools an agent may see, and how.
    Policy,
    /// A harness builtin-tool floor: which of the harness's own tools are removed.
    DenySet,
}

impl LagomAsset {
    /// The settings key prefix for this kind.
    #[must_use]
    pub fn prefix(self) -> &'static str {
        match self {
            Self::Policy => LAGOM_POLICY_PREFIX,
            Self::DenySet => DENY_SET_PREFIX,
        }
    }

    /// The settings key holding `name`.
    #[must_use]
    pub fn key(self, name: &str) -> String {
        format!("{}{name}", self.prefix())
    }

    /// The `agent_routes` column that names an asset of this kind.
    #[must_use]
    pub fn route_column(self) -> &'static str {
        match self {
            Self::Policy => "base_policy_ref",
            Self::DenySet => "deny_set_ref",
        }
    }
}

impl std::fmt::Display for LagomAsset {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::Policy => "lagom policy",
            Self::DenySet => "deny set",
        })
    }
}

/// Where a resolved document came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetOrigin {
    /// The shipped definition; no row overrides it.
    Default,
    /// A row replaces a shipped definition of the same name.
    Changed,
    /// A row with no shipped definition behind it.
    Custom,
}

impl AssetOrigin {
    /// `default`, `changed` or `custom`.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::Changed => "changed",
            Self::Custom => "custom",
        }
    }
}

/// One resolved lagom ceiling.
#[derive(Debug, Clone, PartialEq)]
pub struct LagomPolicyEntry {
    /// The name routes use.
    pub name: String,
    /// Shipped, changed or custom.
    pub origin: AssetOrigin,
    /// The shipped definition's one-line note, when a shipped definition exists.
    pub note: Option<String>,
    /// The sealed ceiling.
    pub policy: Policy,
}

impl LagomPolicyEntry {
    /// The ceiling as the lagom policy document a `set` would store.
    #[must_use]
    pub fn document(&self) -> Json {
        lagom_core::document::to_value(&self.policy)
    }

    /// Whether this ceiling keeps the tool named `tool`: its own entry's presence, else the
    /// ceiling's default, as lagom resolves it before it shows a session a tool.
    #[must_use]
    pub fn keeps(&self, tool: &str) -> bool {
        self.policy
            .tools
            .get(tool)
            .and_then(|entry| entry.presence)
            .unwrap_or(self.policy.default_presence)
            == Presence::Keep
    }
}

impl DenySetEntry {
    /// The floor as the JSON document a `set` would store.
    ///
    /// # Errors
    /// Serialization, which a validated document never fails.
    pub fn document(&self) -> Result<Json, SettingsError> {
        Ok(serde_json::to_value(&self.deny_set)?)
    }
}

/// A stored row that fails the write rule, named so a listing can show it
/// beside the rows that resolve. Spawn still refuses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorruptAsset {
    /// The name routes use.
    pub name: String,
    /// The settings key holding it.
    pub key: String,
    /// Why it fails the write rule.
    pub reason: String,
}

/// Every document of one kind: those that resolve, and the stored rows that do
/// not.
#[derive(Debug, Clone, PartialEq)]
pub struct AssetListing<T> {
    /// Resolved documents, ordered by name.
    pub entries: Vec<T>,
    /// Stored rows that fail the write rule, ordered by name. A shipped name
    /// here does NOT fall back to its shipped definition.
    pub corrupt: Vec<CorruptAsset>,
}

/// One resolved deny set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DenySetEntry {
    /// The name routes use.
    pub name: String,
    /// Shipped, changed or custom.
    pub origin: AssetOrigin,
    /// The shipped definition's one-line note, when a shipped definition exists.
    pub note: Option<String>,
    /// The floor.
    pub deny_set: DenySetDocument,
}

/// A spawned agent's declared builtin-tool floor, in its stored form.
///
/// `deny_unknown_fields` and a required `deny`: a misspelled key or a missing
/// list must refuse, because the alternative is a document that parses to an
/// EMPTY floor and hands the agent its harness's full builtin surface.
/// An empty `deny` written out is legal and means "deny nothing".
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DenySetDocument {
    /// Tool names in the harness's own spelling. Matched exactly by every
    /// harness Hylla drives, so no normalisation.
    pub deny: Vec<String>,
    /// Tool rules the harness may run without asking.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub allow: Vec<String>,
    /// Harness launch flags, appended verbatim.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub args: Vec<String>,
    /// Extra keys for the harness's generated settings file.
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub settings: Map<String, Json>,
    /// Argv tokens a declaration may pass through. Absent vouches for nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub argv_allow: Vec<String>,
    /// Config keys a declaration may set. Absent vouches for nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub config_allow: Vec<String>,
}

/// The env switches a floor's `settings.env` may set. Each
/// turns a harness feature OFF and carries no secret. Any other name is
/// refused: a declared env value belongs in the environment, never on disk.
pub const FLOOR_ENV_SWITCHES: [&str; 5] = [
    "CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC",
    "CLAUDE_CODE_DISABLE_CLAUDE_MDS",
    "CLAUDE_AGENT_SDK_DISABLE_BUILTIN_AGENTS",
    "CLAUDE_CODE_DISABLE_BACKGROUND_TASKS",
    "CLAUDE_CODE_DISABLE_CRON",
];

/// The only value a listed switch may carry.
pub const FLOOR_ENV_SWITCH_ON: &str = "1";

impl DenySetDocument {
    /// Refuses any `settings.env` entry that is not a listed switch set to
    /// `"1"`. The reason names the variable and never its value.
    ///
    /// # Errors
    /// The refusal reason.
    pub fn check_env(&self) -> Result<(), String> {
        let Some(env) = self.settings.get("env") else {
            return Ok(());
        };
        let Json::Object(env) = env else {
            return Err("`settings.env` must be an object of NAME: \"1\" switches".to_owned());
        };
        for (name, value) in env {
            if !FLOOR_ENV_SWITCHES.contains(&name.as_str()) {
                return Err(format!(
                    "`settings.env` sets `{name}`, which is not a listed non-secret switch; \
                     the listed names are {}",
                    FLOOR_ENV_SWITCHES.join(", ")
                ));
            }
            if value.as_str() != Some(FLOOR_ENV_SWITCH_ON) {
                return Err(format!(
                    "`settings.env` `{name}` must be the string \"{FLOOR_ENV_SWITCH_ON}\""
                ));
            }
        }
        Ok(())
    }
}

/// One shipped ceiling.
#[derive(Debug, Clone, PartialEq)]
pub struct ShippedLagomPolicy {
    /// The name routes use.
    pub name: String,
    /// What it is for, in one line.
    pub note: String,
    /// The sealed ceiling.
    pub policy: Policy,
}

/// One shipped deny set.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShippedDenySet {
    /// The name routes use.
    pub name: String,
    /// What it is for, in one line.
    pub note: String,
    /// The floor.
    pub deny_set: DenySetDocument,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedPolicy {
    name: String,
    note: String,
    policy: Json,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedDenySet {
    name: String,
    note: String,
    deny_set: Json,
}

/// The ceilings Hylla ships, each checked by the rule a write applies.
///
/// # Errors
/// A malformed shipped seed, as [`SettingsError::CorruptRow`] naming the entry.
pub fn shipped_lagom_policies() -> Result<Vec<ShippedLagomPolicy>, SettingsError> {
    let seeds: Vec<SeedPolicy> = serde_json::from_str(SEED_LAGOM_POLICIES)?;
    seeds
        .into_iter()
        .map(|s| {
            let text = serde_json::to_string(&s.policy)?;
            let policy = parse_lagom_policy(&s.name, &text).map_err(|e| {
                SettingsError::CorruptRow(format!("shipped lagom policy {:?}: {e}", s.name))
            })?;
            Ok(ShippedLagomPolicy {
                name: s.name,
                note: s.note,
                policy,
            })
        })
        .collect()
}

/// The deny sets Hylla ships, each checked by the rule a write applies.
///
/// # Errors
/// A malformed shipped seed, as [`SettingsError::CorruptRow`] naming the entry.
pub fn shipped_deny_sets() -> Result<Vec<ShippedDenySet>, SettingsError> {
    let seeds: Vec<SeedDenySet> = serde_json::from_str(SEED_DENY_SETS)?;
    seeds
        .into_iter()
        .map(|s| {
            let text = serde_json::to_string(&s.deny_set)?;
            let deny_set = parse_deny_set(&s.name, &text).map_err(|e| {
                SettingsError::CorruptRow(format!("shipped deny set {:?}: {e}", s.name))
            })?;
            Ok(ShippedDenySet {
                name: s.name,
                note: s.note,
                deny_set,
            })
        })
        .collect()
}

fn refused(kind: LagomAsset, name: &str, reason: impl Into<String>) -> SettingsError {
    SettingsError::InvalidLagomAsset {
        kind,
        name: name.to_owned(),
        reason: reason.into(),
    }
}

/// Refuses a name that is empty or padded, the same rule a route key follows:
/// nothing narrower, because which names exist is the user's declaration.
fn check_name(kind: LagomAsset, name: &str) -> Result<(), SettingsError> {
    if name.is_empty() {
        return Err(refused(kind, name, "the name is empty"));
    }
    if name != name.trim() {
        return Err(refused(
            kind,
            name,
            "the name has leading or trailing whitespace",
        ));
    }
    Ok(())
}

/// A ceiling that keeps every tool it does not name is no ceiling: an overlay
/// can only narrow it, and there is nothing to narrow.
fn check_sealed(name: &str, policy: &Policy) -> Result<(), SettingsError> {
    if policy.default_presence == Presence::Drop {
        Ok(())
    } else {
        Err(refused(
            LagomAsset::Policy,
            name,
            "default_presence is \"keep\", so the ceiling is open; a ceiling must be \"drop\"",
        ))
    }
}

/// Parses a lagom policy document the way every door stores one: lagom's own
/// strict, versioned reader, then the sealed rule.
///
/// Takes the raw text rather than parsed JSON so lagom sees exactly what the
/// user wrote.
///
/// # Errors
/// [`SettingsError::InvalidLagomAsset`] naming the rule.
pub fn parse_lagom_policy(name: &str, document: &str) -> Result<Policy, SettingsError> {
    check_name(LagomAsset::Policy, name)?;
    let policy = lagom_core::document::parse(document)
        .map_err(|e| refused(LagomAsset::Policy, name, e.to_string()))?;
    check_sealed(name, &policy)?;
    Ok(policy)
}

/// Parses a deny-set document the way every door stores one.
///
/// A key repeated in any object is refused naming the key and where it sits: a parsed object
/// keeps only the last value, so the first would vanish unseen, and the env check would read a
/// value other than the one the user put first.
///
/// # Errors
/// [`SettingsError::InvalidLagomAsset`] naming the rule.
pub fn parse_deny_set(name: &str, document: &str) -> Result<DenySetDocument, SettingsError> {
    check_name(LagomAsset::DenySet, name)?;
    if let Some((key, pointer)) = repeated_key(document) {
        return Err(refused(
            LagomAsset::DenySet,
            name,
            format!("the key `{key}` is repeated at {pointer}"),
        ));
    }
    let doc: DenySetDocument = serde_json::from_str(document)
        .map_err(|e| refused(LagomAsset::DenySet, name, e.to_string()))?;
    doc.check_env()
        .map_err(|reason| refused(LagomAsset::DenySet, name, reason))?;
    Ok(doc)
}

/// The first key repeated within one object of `document`, with its JSON Pointer (RFC 6901).
/// `None` for a document with no repeat, and for text that is not JSON — the typed parse after
/// this names that fault.
fn repeated_key(document: &str) -> Option<(String, String)> {
    let found = RefCell::new(None);
    let mut de = serde_json::Deserializer::from_str(document);
    // Discarded: a repeat is carried out in `found`, and any other fault is the typed parse's.
    let _ = KeyWalk {
        pointer: String::new(),
        found: &found,
    }
    .deserialize(&mut de);
    found.into_inner()
}

/// Walks a JSON value's keys only, stopping at the first repeat within one object.
struct KeyWalk<'a> {
    pointer: String,
    found: &'a RefCell<Option<(String, String)>>,
}

impl KeyWalk<'_> {
    fn child(&self, token: &str) -> Self {
        KeyWalk {
            pointer: format!(
                "{}/{}",
                self.pointer,
                token.replace('~', "~0").replace('/', "~1")
            ),
            found: self.found,
        }
    }
}

impl<'de> DeserializeSeed<'de> for KeyWalk<'_> {
    type Value = ();

    fn deserialize<D: Deserializer<'de>>(self, d: D) -> Result<(), D::Error> {
        d.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for KeyWalk<'_> {
    type Value = ();

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_bool<E>(self, _: bool) -> Result<(), E> {
        Ok(())
    }

    fn visit_i64<E>(self, _: i64) -> Result<(), E> {
        Ok(())
    }

    fn visit_u64<E>(self, _: u64) -> Result<(), E> {
        Ok(())
    }

    fn visit_f64<E>(self, _: f64) -> Result<(), E> {
        Ok(())
    }

    fn visit_str<E>(self, _: &str) -> Result<(), E> {
        Ok(())
    }

    fn visit_unit<E>(self) -> Result<(), E> {
        Ok(())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<(), A::Error> {
        let mut index = 0usize;
        while seq
            .next_element_seed(self.child(&index.to_string()))?
            .is_some()
        {
            index += 1;
        }
        Ok(())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<(), A::Error> {
        let mut seen = std::collections::BTreeSet::new();
        while let Some(key) = map.next_key::<String>()? {
            let child = self.child(&key);
            if !seen.insert(key.clone()) {
                *self.found.borrow_mut() = Some((key, child.pointer));
                return Err(serde::de::Error::custom("repeated key"));
            }
            map.next_value_seed(child)?;
        }
        Ok(())
    }
}

/// A stored row that no longer passes the write rule — written by another
/// build, or by hand — is corrupt, never repaired or skipped.
fn stored_row_corrupt(kind: LagomAsset, name: &str, e: &SettingsError) -> SettingsError {
    SettingsError::CorruptRow(format!(
        "settings row `{}` is not a valid {kind}: {e}",
        kind.key(name)
    ))
}

fn corrupt_asset(kind: LagomAsset, name: &str, e: &SettingsError) -> CorruptAsset {
    CorruptAsset {
        name: name.to_owned(),
        key: kind.key(name),
        reason: e.to_string(),
    }
}

fn stored_policy(name: &str, value: &Json) -> Result<Policy, SettingsError> {
    let text = serde_json::to_string(value)?;
    parse_lagom_policy(name, &text).map_err(|e| stored_row_corrupt(LagomAsset::Policy, name, &e))
}

fn stored_deny_set(name: &str, value: &Json) -> Result<DenySetDocument, SettingsError> {
    let text = serde_json::to_string(value)?;
    parse_deny_set(name, &text).map_err(|e| stored_row_corrupt(LagomAsset::DenySet, name, &e))
}

fn origin(row: bool, shipped: bool) -> AssetOrigin {
    match (row, shipped) {
        (true, true) => AssetOrigin::Changed,
        (true, false) => AssetOrigin::Custom,
        (false, _) => AssetOrigin::Default,
    }
}

/// Every shipped name of `kind`.
///
/// # Errors
/// As [`shipped_lagom_policies`] / [`shipped_deny_sets`].
pub fn shipped_names(kind: LagomAsset) -> Result<Vec<String>, SettingsError> {
    Ok(match kind {
        LagomAsset::Policy => shipped_lagom_policies()?
            .into_iter()
            .map(|s| s.name)
            .collect(),
        LagomAsset::DenySet => shipped_deny_sets()?.into_iter().map(|s| s.name).collect(),
    })
}

impl SettingsDb {
    /// The ceiling named `name`: its row, else its shipped definition, else
    /// `None`. Reading creates nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidLagomAsset`] for an unusable name;
    /// [`SettingsError::CorruptRow`] for a stored row that fails the write rule;
    /// driver failures.
    pub async fn lagom_policy(
        &self,
        name: &str,
    ) -> Result<Option<LagomPolicyEntry>, SettingsError> {
        check_name(LagomAsset::Policy, name)?;
        let shipped = shipped_lagom_policies()?
            .into_iter()
            .find(|s| s.name == name);
        let row = self.setting_get(&LagomAsset::Policy.key(name)).await?;
        let policy = match (&row, &shipped) {
            (Some(row), _) => stored_policy(name, &row.value)?,
            (None, Some(s)) => s.policy.clone(),
            (None, None) => return Ok(None),
        };
        Ok(Some(LagomPolicyEntry {
            name: name.to_owned(),
            origin: origin(row.is_some(), shipped.is_some()),
            note: shipped.map(|s| s.note),
            policy,
        }))
    }

    /// Every ceiling, shipped and stored, ordered by name. One bad row is named
    /// in [`AssetListing::corrupt`] rather than hiding the others.
    ///
    /// # Errors
    /// A malformed shipped seed; driver failures.
    pub async fn lagom_policies(&self) -> Result<AssetListing<LagomPolicyEntry>, SettingsError> {
        let mut by_name: BTreeMap<String, LagomPolicyEntry> = shipped_lagom_policies()?
            .into_iter()
            .map(|s| {
                (
                    s.name.clone(),
                    LagomPolicyEntry {
                        name: s.name,
                        origin: AssetOrigin::Default,
                        note: Some(s.note),
                        policy: s.policy,
                    },
                )
            })
            .collect();
        let mut corrupt = Vec::new();
        for row in self.setting_list_prefix(LAGOM_POLICY_PREFIX).await?.items {
            let Some(name) = row.key.strip_prefix(LAGOM_POLICY_PREFIX) else {
                continue;
            };
            let shipped = by_name.remove(name);
            match stored_policy(name, &row.value) {
                Ok(policy) => {
                    by_name.insert(
                        name.to_owned(),
                        LagomPolicyEntry {
                            name: name.to_owned(),
                            origin: origin(true, shipped.is_some()),
                            note: shipped.and_then(|s| s.note),
                            policy,
                        },
                    );
                }
                Err(e) => corrupt.push(corrupt_asset(LagomAsset::Policy, name, &e)),
            }
        }
        Ok(AssetListing {
            entries: by_name.into_values().collect(),
            corrupt,
        })
    }

    /// Stores the ceiling `name` from a lagom policy document, replacing any
    /// row. The document is checked first; a refusal writes nothing. Returns
    /// the entry as it now resolves.
    ///
    /// # Errors
    /// [`SettingsError::InvalidLagomAsset`] naming the rule; driver failures.
    pub async fn lagom_policy_set(
        &self,
        name: &str,
        document: &str,
    ) -> Result<LagomPolicyEntry, SettingsError> {
        let policy = parse_lagom_policy(name, document)?;
        self.setting_set(
            &LagomAsset::Policy.key(name),
            &lagom_core::document::to_value(&policy),
        )
        .await?;
        self.lagom_policy(name).await?.ok_or_else(|| {
            SettingsError::CorruptRow(format!(
                "settings row `{}` absent after a successful write",
                LagomAsset::Policy.key(name)
            ))
        })
    }

    /// Deletes the ceiling row `name`. A shipped name falls back to its shipped
    /// definition. A custom name that a route or an agent type still names is
    /// refused.
    ///
    /// # Errors
    /// [`SettingsError::InvalidLagomAsset`] for an unusable name;
    /// [`SettingsError::LagomAssetInUse`]; driver failures.
    pub async fn lagom_policy_reset(&self, name: &str) -> Result<bool, SettingsError> {
        self.reset_asset(LagomAsset::Policy, name).await
    }

    /// The deny set named `name`: its row, else its shipped definition, else
    /// `None`. Reading creates nothing.
    ///
    /// # Errors
    /// As [`Self::lagom_policy`].
    pub async fn deny_set(&self, name: &str) -> Result<Option<DenySetEntry>, SettingsError> {
        check_name(LagomAsset::DenySet, name)?;
        let shipped = shipped_deny_sets()?.into_iter().find(|s| s.name == name);
        let row = self.setting_get(&LagomAsset::DenySet.key(name)).await?;
        let deny_set = match (&row, &shipped) {
            (Some(row), _) => stored_deny_set(name, &row.value)?,
            (None, Some(s)) => s.deny_set.clone(),
            (None, None) => return Ok(None),
        };
        Ok(Some(DenySetEntry {
            name: name.to_owned(),
            origin: origin(row.is_some(), shipped.is_some()),
            note: shipped.map(|s| s.note),
            deny_set,
        }))
    }

    /// Every deny set, shipped and stored, ordered by name, as
    /// [`Self::lagom_policies`].
    ///
    /// # Errors
    /// As [`Self::lagom_policies`].
    pub async fn deny_sets(&self) -> Result<AssetListing<DenySetEntry>, SettingsError> {
        let mut by_name: BTreeMap<String, DenySetEntry> = shipped_deny_sets()?
            .into_iter()
            .map(|s| {
                (
                    s.name.clone(),
                    DenySetEntry {
                        name: s.name,
                        origin: AssetOrigin::Default,
                        note: Some(s.note),
                        deny_set: s.deny_set,
                    },
                )
            })
            .collect();
        let mut corrupt = Vec::new();
        for row in self.setting_list_prefix(DENY_SET_PREFIX).await?.items {
            let Some(name) = row.key.strip_prefix(DENY_SET_PREFIX) else {
                continue;
            };
            let shipped = by_name.remove(name);
            match stored_deny_set(name, &row.value) {
                Ok(deny_set) => {
                    by_name.insert(
                        name.to_owned(),
                        DenySetEntry {
                            name: name.to_owned(),
                            origin: origin(true, shipped.is_some()),
                            note: shipped.and_then(|s| s.note),
                            deny_set,
                        },
                    );
                }
                Err(e) => corrupt.push(corrupt_asset(LagomAsset::DenySet, name, &e)),
            }
        }
        Ok(AssetListing {
            entries: by_name.into_values().collect(),
            corrupt,
        })
    }

    /// Stores the deny set `name` from its JSON document, replacing any row.
    /// The document is checked first; a refusal writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidLagomAsset`] naming the rule; driver failures.
    pub async fn deny_set_set(
        &self,
        name: &str,
        document: &str,
    ) -> Result<DenySetEntry, SettingsError> {
        let deny_set = parse_deny_set(name, document)?;
        self.setting_set(
            &LagomAsset::DenySet.key(name),
            &serde_json::to_value(&deny_set)?,
        )
        .await?;
        self.deny_set(name).await?.ok_or_else(|| {
            SettingsError::CorruptRow(format!(
                "settings row `{}` absent after a successful write",
                LagomAsset::DenySet.key(name)
            ))
        })
    }

    /// Deletes the deny-set row `name`, as [`Self::lagom_policy_reset`].
    ///
    /// # Errors
    /// As [`Self::lagom_policy_reset`].
    pub async fn deny_set_reset(&self, name: &str) -> Result<bool, SettingsError> {
        self.reset_asset(LagomAsset::DenySet, name).await
    }

    /// Whether `name` resolves to a document of `kind`. An unusable name
    /// resolves to nothing.
    ///
    /// # Errors
    /// Driver failures, or a malformed shipped seed.
    pub async fn lagom_asset_declared(
        &self,
        kind: LagomAsset,
        name: &str,
    ) -> Result<bool, SettingsError> {
        if check_name(kind, name).is_err() {
            return Ok(false);
        }
        if shipped_names(kind)?.iter().any(|n| n == name) {
            return Ok(true);
        }
        Ok(self.setting_get(&kind.key(name)).await?.is_some())
    }

    /// The row delete and the in-use check share one write transaction, so a
    /// route or an agent type cannot be counted as absent and then bind the
    /// name before the row goes. Agent types name only ceilings.
    async fn reset_asset(&self, kind: LagomAsset, name: &str) -> Result<bool, SettingsError> {
        check_name(kind, name)?;
        let shipped = shipped_names(kind)?.iter().any(|n| n == name);
        let name = name.to_owned();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                if !shipped {
                    let mut agent_types = routes_naming(&tx, kind, &name)?;
                    if kind == LagomAsset::Policy {
                        agent_types.extend(
                            agent_types_naming_ceiling(&tx, &name)?
                                .into_iter()
                                .map(|type_name| format!("agent type {type_name}")),
                        );
                    }
                    if !agent_types.is_empty() {
                        return Err(SettingsError::LagomAssetInUse {
                            kind,
                            name,
                            agent_types,
                        });
                    }
                }
                // Counted from the rows the delete returns, which are its own.
                let removed = tx
                    .query(
                        "DELETE FROM settings WHERE key = ?1 RETURNING key",
                        [Value::Text(kind.key(&name))],
                    )
                    .seal()?
                    .len();
                commit_migration_tx(tx)?;
                Ok(removed > 0)
            })
            .await
    }
}

/// [`SettingsDb::lagom_asset_declared`] read inside the caller's transaction,
/// so a write that names an asset checks it in the same transaction it writes in.
pub(crate) fn lagom_asset_declared_on(
    tx: &Transaction,
    kind: LagomAsset,
    name: &str,
) -> Result<bool, SettingsError> {
    if check_name(kind, name).is_err() {
        return Ok(false);
    }
    if shipped_names(kind)?.iter().any(|n| n == name) {
        return Ok(true);
    }
    let mut rows = tx
        .query(
            "SELECT 1 FROM settings WHERE key = ?1",
            [Value::Text(kind.key(name))],
        )
        .seal()?;
    Ok(rows.next().is_some())
}

/// `agent_type` of every route whose column for `kind` names `name`, ascending.
fn routes_naming(
    tx: &Transaction,
    kind: LagomAsset,
    name: &str,
) -> Result<Vec<String>, SettingsError> {
    tx.query(
        &format!(
            "SELECT agent_type FROM agent_routes WHERE {} = ?1 ORDER BY agent_type",
            kind.route_column()
        ),
        [Value::Text(name.to_owned())],
    )
    .seal()?
    .map(|row| row.get::<String>(0).seal())
    .collect()
}

/// The shipped name a pre-settings asset ref referred to, when the ref is
/// exactly the relative form earlier releases shipped: `<name>.toml` for a
/// ceiling, `deny/<name>.toml` for a deny set. Any other path — another
/// directory, an absolute path — may be a user's own edited copy, so it is left
/// as written and lowering refuses it naming the path.
fn shipped_name_of_ref(kind: LagomAsset, reference: &str, shipped: &[String]) -> Option<String> {
    let rest = match kind {
        LagomAsset::Policy => reference,
        LagomAsset::DenySet => reference.strip_prefix("deny/")?,
    };
    let stem = rest.strip_suffix(".toml")?;
    shipped.iter().any(|n| n == stem).then(|| stem.to_owned())
}

/// The migration step that moved lagom assets into `settings.db`: every route
/// ref naming a shipped asset by its old relative ref is rewritten to the name,
/// and the retired `lagom` row that held the asset directory is deleted.
///
/// A route that was unedited before the rename stays unedited after it: its
/// seed record moves to the renamed body, so the route seed can still move it
/// to a newer shipped body rather than reading it as a user edit.
///
/// # Errors
/// Driver failures, or a malformed shipped seed.
pub(crate) fn rename_route_refs(tx: &Transaction) -> Result<(), SettingsError> {
    let policies = shipped_names(LagomAsset::Policy)?;
    let deny_sets = shipped_names(LagomAsset::DenySet)?;
    let rows = tx
        .query(
            "SELECT agent_type, base_policy_ref, deny_set_ref FROM agent_routes",
            (),
        )
        .seal()?;
    let mut renames = Vec::new();
    for row in rows {
        let agent_type: String = row.get(0).seal()?;
        let base: String = row.get(1).seal()?;
        let deny: Option<String> = row.get(2).seal()?;
        let new_base = shipped_name_of_ref(LagomAsset::Policy, &base, &policies);
        let new_deny = deny
            .as_deref()
            .and_then(|d| shipped_name_of_ref(LagomAsset::DenySet, d, &deny_sets));
        if new_base.is_some() || new_deny.is_some() {
            renames.push((
                agent_type,
                new_base.unwrap_or(base),
                new_deny.map_or(deny, Some),
            ));
        }
    }
    for (agent_type, base, deny) in renames {
        // This step runs before the table has `max_turns`.
        let before = crate::routes::route_hash_before_max_turns(tx, &agent_type)?;
        let recorded = crate::seed::seed_record(tx, crate::routes::ROUTE_SEED_SET, &agent_type)?;
        tx.execute(
            "UPDATE agent_routes SET base_policy_ref = ?2, deny_set_ref = ?3 WHERE agent_type = ?1",
            [
                Value::Text(agent_type.clone()),
                Value::Text(base),
                deny.map_or(Value::Null, Value::Text),
            ],
        )
        .seal()?;
        let unedited = matches!((&recorded, &before), (Some(Some(r)), Some(b)) if r == b);
        if unedited
            && let Some(after) = crate::routes::route_hash_before_max_turns(tx, &agent_type)?
        {
            tx.execute(
                "UPDATE shipped_seed_rows SET seeded_hash = ?3 WHERE seed_set = ?1 AND seed_key = ?2",
                [
                    Value::Text(crate::routes::ROUTE_SEED_SET.to_owned()),
                    Value::Text(agent_type),
                    Value::Text(after),
                ],
            )
            .seal()?;
        }
    }
    Ok(())
}

/// Deletes the retired `lagom` settings row, which named a directory of asset
/// files that nothing reads any more.
pub(crate) fn delete_policy_root_row(tx: &Transaction) -> Result<(), SettingsError> {
    tx.execute("DELETE FROM settings WHERE key = 'lagom'", ())
        .seal()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    const SEALED: &str = r#"{"lagom_policy":1,"default_presence":"drop","tools":{"hylla_search":{"presence":"keep"}}}"#;

    /// A ceiling keeps a tool its entry keeps, and no tool its entry drops or that it names
    /// with no presence or not at all, since a sealed ceiling's default drops.
    ///
    /// Red: in `LagomPolicyEntry::keeps`, compare with `Presence::Drop`.
    #[test]
    fn a_ceiling_keeps_only_the_tools_its_entries_keep() {
        let policy = parse_lagom_policy(
            "kept",
            r#"{"lagom_policy":1,"default_presence":"drop","tools":{
                "hylla_search":{"presence":"keep"},
                "hylla_card_get":{"presence":"drop"},
                "hylla_board_get":{"description":"passthrough"}
            }}"#,
        )
        .expect("a sealed ceiling");
        let entry = LagomPolicyEntry {
            name: "kept".to_owned(),
            origin: AssetOrigin::Custom,
            note: None,
            policy,
        };
        for (tool, want) in [
            ("hylla_search", true),
            ("hylla_card_get", false),
            ("hylla_board_get", false),
            ("hylla_never_named", false),
        ] {
            assert_eq!(entry.keeps(tool), want, "{tool}");
        }
    }

    #[tokio::test]
    async fn graph_reader_resolves_to_only_the_session_graph_reads() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let reader = db
            .lagom_policy("graph-reader")
            .await
            .expect("read")
            .expect("ships");
        assert_eq!(reader.origin, AssetOrigin::Default);
        assert_eq!(reader.policy.default_presence, Presence::Drop);
        let reads = [
            "hylla_search",
            "hylla_node_full",
            "hylla_graph_nav",
            "hylla_imports_find",
            "hylla_god_nodes",
            "hylla_shortest_path",
            "hylla_graph_stats",
            "hylla_query",
        ];
        assert_eq!(reader.policy.tools.len(), reads.len());
        for tool in reads {
            assert!(reader.keeps(tool), "{tool}");
        }
    }

    #[test]
    fn every_shipped_document_passes_the_write_rule() {
        let policies = shipped_lagom_policies().expect("shipped ceilings");
        let names: Vec<&str> = policies.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "board-agent",
                "builder",
                "concept",
                "concept-judge",
                "enrichment",
                "gdd-editor",
                "graph-reader",
                "orchestrator",
                "planner",
                "researcher",
                "summary",
                "workflow-step"
            ]
        );
        for p in &policies {
            assert_eq!(p.policy.default_presence, Presence::Drop, "{}", p.name);
            assert!(!p.note.trim().is_empty(), "{} has no note", p.name);
        }
        let deny = shipped_deny_sets().expect("shipped deny sets");
        let names: Vec<&str> = deny.iter().map(|d| d.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "claude-concept",
                "claude-default",
                "claude-gdd",
                "claude-summary",
                "codex-default",
                "omp-default"
            ]
        );
    }

    /// Hylla sends no telemetry, so every shipped Claude floor turns off Claude Code's
    /// non-essential traffic (usage metrics, error reports, surveys). A Claude set is one whose
    /// vouch list starts with `claude`, so a new set cannot escape by its name.
    #[test]
    fn every_shipped_claude_deny_set_turns_off_nonessential_traffic() {
        let claude: Vec<ShippedDenySet> = shipped_deny_sets()
            .expect("shipped deny sets")
            .into_iter()
            .filter(|s| s.deny_set.argv_allow.first().map(String::as_str) == Some("claude"))
            .collect();
        assert!(
            claude.len() >= 4,
            "the shipped Claude deny sets read short, so the check below could pass vacuously: {:?}",
            claude.iter().map(|s| &s.name).collect::<Vec<_>>()
        );
        for set in &claude {
            let switch = set
                .deny_set
                .settings
                .get("env")
                .and_then(|env| env.get("CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC"))
                .and_then(Json::as_str);
            assert_eq!(
                switch,
                Some(FLOOR_ENV_SWITCH_ON),
                "{}: Claude Code's non-essential traffic is not turned off",
                set.name
            );
        }
    }

    /// The shipped routes name only shipped assets, so a fresh install resolves.
    #[test]
    fn every_shipped_route_names_a_shipped_asset() {
        let policies = shipped_names(LagomAsset::Policy).expect("names");
        let deny = shipped_names(LagomAsset::DenySet).expect("names");
        for route in crate::shipped_agent_routes().expect("routes") {
            assert!(
                policies.contains(&route.base_policy_ref),
                "{}",
                route.base_policy_ref
            );
            let d = route
                .deny_set_ref
                .expect("a shipped route declares a floor");
            assert!(deny.contains(&d), "{d}");
        }
    }

    #[tokio::test]
    async fn a_shipped_name_resolves_with_no_row_and_reading_creates_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let before = db.setting_list(None).await.expect("list").items.len();
        let got = db
            .lagom_policy("summary")
            .await
            .expect("read")
            .expect("ships");
        assert_eq!(got.origin, AssetOrigin::Default);
        assert!(got.policy.tools.contains_key("hylla_submit_summary"));
        assert!(db.deny_set("claude-summary").await.expect("read").is_some());
        db.lagom_policies().await.expect("list");
        db.deny_sets().await.expect("list");
        assert_eq!(
            db.setting_list(None).await.expect("list").items.len(),
            before
        );
        assert!(db.lagom_policy("no-such").await.expect("read").is_none());
    }

    /// Write, read back, override a shipped default, reset back to it.
    #[tokio::test]
    async fn a_row_round_trips_overrides_the_default_and_reset_restores_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let stored = db.lagom_policy_set("summary", SEALED).await.expect("set");
        assert_eq!(stored.origin, AssetOrigin::Changed);
        assert_eq!(
            stored.policy,
            lagom_core::document::parse(SEALED).expect("parse")
        );
        let read = db
            .lagom_policy("summary")
            .await
            .expect("read")
            .expect("row");
        assert_eq!(read, stored);
        assert!(db.lagom_policy_reset("summary").await.expect("reset"));
        let back = db
            .lagom_policy("summary")
            .await
            .expect("read")
            .expect("ships");
        assert_eq!(back.origin, AssetOrigin::Default);
        assert!(back.policy.tools.contains_key("hylla_submit_summary"));

        let custom = db.lagom_policy_set("mine", SEALED).await.expect("custom");
        assert_eq!(custom.origin, AssetOrigin::Custom);
        let listed: Vec<(String, &str)> = db
            .lagom_policies()
            .await
            .expect("list")
            .entries
            .into_iter()
            .map(|e| (e.name, e.origin.as_str()))
            .collect();
        assert!(
            listed.contains(&("mine".to_owned(), "custom")),
            "{listed:?}"
        );
        assert!(
            listed.contains(&("summary".to_owned(), "default")),
            "{listed:?}"
        );
    }

    /// One bad stored row is named beside every row that resolves; a shipped
    /// name with a bad row is reported bad, never shown as its default.
    #[tokio::test]
    async fn a_listing_names_a_bad_row_and_still_shows_the_others() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lagom_policy_set("mine", SEALED).await.expect("good row");
        for key in ["lagom.policy.broken", "lagom.policy.summary"] {
            db.setting_set(
                key,
                &serde_json::json!({"lagom_policy": 1, "default_presence": "keep"}),
            )
            .await
            .expect("a row another build wrote");
        }
        db.setting_set("deny_set.broken", &serde_json::json!({"denny": []}))
            .await
            .expect("a row another build wrote");

        let policies = db.lagom_policies().await.expect("the listing survives");
        let names: Vec<&str> = policies.entries.iter().map(|e| e.name.as_str()).collect();
        assert!(
            names.contains(&"mine") && names.contains(&"concept"),
            "{names:?}"
        );
        assert!(!names.contains(&"summary"), "{names:?}");
        let bad: Vec<(&str, &str)> = policies
            .corrupt
            .iter()
            .map(|c| (c.name.as_str(), c.key.as_str()))
            .collect();
        assert_eq!(
            bad,
            [
                ("broken", "lagom.policy.broken"),
                ("summary", "lagom.policy.summary")
            ]
        );
        assert!(
            policies.corrupt.iter().all(|c| c.reason.contains("open")),
            "{:?}",
            policies.corrupt
        );

        let deny = db.deny_sets().await.expect("the listing survives");
        assert!(deny.entries.iter().any(|e| e.name == "claude-summary"));
        assert_eq!(deny.corrupt.len(), 1, "{:?}", deny.corrupt);
        assert_eq!(deny.corrupt[0].key, "deny_set.broken");
        assert!(
            deny.corrupt[0].reason.contains("denny"),
            "{:?}",
            deny.corrupt
        );
    }

    /// Every refusal names the rule and leaves the stored row unchanged.
    #[tokio::test]
    async fn every_bad_document_is_refused_and_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lagom_policy_set("mine", SEALED).await.expect("control");
        let before = db.setting_get("lagom.policy.mine").await.expect("get");
        for (doc, needle) in [
            (
                r#"{"lagom_policy":1,"default_presence":"drop","toolz":{}}"#,
                "toolz",
            ),
            (r#"{"lagom_policy":1,"tools":{}}"#, "default_presence"),
            (
                r#"{"lagom_policy":2,"default_presence":"drop"}"#,
                "format 2",
            ),
            (r#"{"default_presence":"drop"}"#, "lagom_policy"),
            (r#"{"lagom_policy":1,"default_presence":"keep"}"#, "open"),
            ("not json", "not JSON"),
        ] {
            let err = db.lagom_policy_set("mine", doc).await.expect_err("refused");
            assert!(err.is_declaration_refusal(), "{err:?}");
            assert!(err.to_string().contains(needle), "{doc}: {err}");
            assert_eq!(
                db.setting_get("lagom.policy.mine").await.expect("get"),
                before
            );
        }
        for name in ["", " mine", "mine "] {
            let err = db.lagom_policy_set(name, SEALED).await.expect_err("name");
            assert!(
                matches!(err, SettingsError::InvalidLagomAsset { .. }),
                "{err:?}"
            );
        }
    }

    #[tokio::test]
    async fn a_deny_set_env_value_off_the_switch_list_is_refused_naming_only_the_variable() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let doc = r#"{"deny":[],"settings":{"env":{"ANTHROPIC_API_KEY":"sk-floor-leak"}}}"#;
        let err = db.deny_set_set("mine", doc).await.expect_err("refused");
        let rendered = format!("{err} {err:?}");
        assert!(rendered.contains("ANTHROPIC_API_KEY"), "{rendered}");
        assert!(!rendered.contains("sk-floor-leak"), "{rendered}");
        assert!(
            db.setting_get("deny_set.mine")
                .await
                .expect("get")
                .is_none()
        );
        for doc in [r#"{"allow":[]}"#, r#"{"deny":[],"denny":[]}"#] {
            db.deny_set_set("mine", doc)
                .await
                .expect_err("shape refused");
        }
        let ok = db
            .deny_set_set(
                "mine",
                r#"{"deny":["Bash"],"settings":{"env":{"CLAUDE_CODE_DISABLE_CRON":"1"}}}"#,
            )
            .await
            .expect("listed switch");
        assert_eq!(ok.deny_set.deny, ["Bash"]);
        assert_eq!(ok.origin, AssetOrigin::Custom);
    }

    /// A key repeated in ANY object is refused naming the key and its pointer, and writes
    /// nothing. The same name in DIFFERENT objects is not a repeat.
    #[tokio::test]
    async fn a_deny_set_repeating_a_key_anywhere_is_refused_naming_key_and_path() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (doc, key, pointer) in [
            (r#"{"deny":[],"deny":["Bash"]}"#, "deny", "/deny"),
            (
                r#"{"deny":[],"settings":{"env":{"CLAUDE_CODE_DISABLE_CRON":"1","CLAUDE_CODE_DISABLE_CRON":"1"}}}"#,
                "CLAUDE_CODE_DISABLE_CRON",
                "/settings/env/CLAUDE_CODE_DISABLE_CRON",
            ),
            (
                r#"{"deny":[],"settings":{"hooks":[{"a":1},{"a":1,"a":2}]}}"#,
                "a",
                "/settings/hooks/1/a",
            ),
            (
                r#"{"deny":[],"settings":{"a/b~c":1,"a/b~c":2}}"#,
                "a/b~c",
                "/settings/a~1b~0c",
            ),
        ] {
            let err = db.deny_set_set("mine", doc).await.expect_err("refused");
            assert!(
                matches!(err, SettingsError::InvalidLagomAsset { .. }),
                "{doc}: {err:?}"
            );
            let shown = err.to_string();
            assert!(
                shown.contains(&format!("`{key}`")) && shown.contains(pointer),
                "{doc}: {shown}"
            );
            assert!(
                db.setting_get("deny_set.mine")
                    .await
                    .expect("get")
                    .is_none()
            );
        }
        db.deny_set_set(
            "mine",
            r#"{"deny":["deny"],"settings":{"deny":1,"x":{"deny":2}}}"#,
        )
        .await
        .expect("the same name in different objects is no repeat");
    }

    /// A custom asset a route names cannot be reset out from under it; a shipped
    /// name can, because it falls back to the shipped definition.
    #[tokio::test]
    async fn a_custom_asset_a_route_names_cannot_be_reset() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_agent_routes().await.expect("seed");
        db.lagom_policy_set("mine", SEALED).await.expect("custom");
        let mut route = db
            .routes_get("enrichment")
            .await
            .expect("get")
            .expect("ships");
        route.base_policy_ref = "mine".to_owned();
        db.routes_set(&route).await.expect("route names it");
        match db.lagom_policy_reset("mine").await {
            Err(SettingsError::LagomAssetInUse { agent_types, .. }) => {
                assert_eq!(agent_types, ["enrichment"]);
            }
            other => panic!("expected LagomAssetInUse, got {other:?}"),
        }
        assert!(db.lagom_policy("mine").await.expect("read").is_some());

        db.lagom_policy_set("summary", SEALED)
            .await
            .expect("override");
        route.base_policy_ref = "summary".to_owned();
        db.routes_set(&route).await.expect("back to shipped");
        assert!(
            db.lagom_policy_reset("summary")
                .await
                .expect("shipped resets")
        );
        assert!(db.lagom_policy_reset("mine").await.expect("unused resets"));
    }

    /// A custom ceiling an agent type names cannot be reset out from under it,
    /// and the ceiling and the type stay as they were. Once the type names
    /// another ceiling, the same reset goes through.
    #[tokio::test]
    async fn a_custom_ceiling_an_agent_type_names_cannot_be_reset() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.lagom_policy_set("mine", SEALED).await.expect("custom");
        let declared = crate::AgentTypeDeclaration {
            name: "mine-type".to_owned(),
            constitutions: vec!["shared".to_owned()],
            lagom_limit: "mine".to_owned(),
            profile: String::new(),
            prompt_parts: vec!["role".to_owned()],
            skills: vec!["build".to_owned()],
            naming_rule: "builder-{n}".to_owned(),
            start_folder_rule: "copy the ignored files".to_owned(),
            working_folder_rule: "lanes/wt-{name}".to_owned(),
            when_cut_off: crate::WhenCutOff::Offer,
            fresh_or_kept: crate::AgentTypeFreshOrKept::FollowBoard,
            model: String::new(),
        };
        let created = db
            .agent_type_upsert(None, &declared.stated())
            .await
            .expect("the type names the ceiling");
        let ceiling = db.lagom_policy("mine").await.expect("read");
        assert!(ceiling.is_some());

        match db.lagom_policy_reset("mine").await {
            Err(SettingsError::LagomAssetInUse {
                kind,
                name,
                agent_types,
            }) => {
                assert_eq!(kind, LagomAsset::Policy);
                assert_eq!(name, "mine");
                assert_eq!(agent_types, ["agent type mine-type"]);
            }
            other => panic!("expected LagomAssetInUse, got {other:?}"),
        }
        assert_eq!(db.lagom_policy("mine").await.expect("read"), ceiling);
        assert_eq!(
            db.agent_type_get(&created.id).await.expect("get"),
            Some(created.clone())
        );

        let mut moved = declared;
        moved.lagom_limit = "builder".to_owned();
        db.agent_type_upsert(Some(&created.id), &moved.stated())
            .await
            .expect("the type names another ceiling");
        assert!(db.lagom_policy_reset("mine").await.expect("unused resets"));
        assert!(db.lagom_policy("mine").await.expect("read").is_none());
    }

    /// A route naming an undeclared ceiling reads exactly this message, the
    /// same whether a route or an agent type shares the variant.
    #[tokio::test]
    async fn a_route_naming_an_undeclared_ceiling_reads_its_exact_message() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_agent_routes().await.expect("seed");
        let mut route = db
            .routes_get("enrichment")
            .await
            .expect("get")
            .expect("ships");
        route.base_policy_ref = "no-such".to_owned();
        route.deny_set_ref = Some("claude-summary".to_owned());
        let err = db.routes_set(&route).await.expect_err("refused");
        assert_eq!(
            err.to_string(),
            "agent_routes.base_policy_ref names lagom policy \"no-such\", which is not \
             declared; `hylla settings list` shows the declared names"
        );
    }

    /// A route naming an asset nobody declared is refused at the write.
    #[tokio::test]
    async fn a_route_naming_an_undeclared_asset_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_agent_routes().await.expect("seed");
        let route = db
            .routes_get("enrichment")
            .await
            .expect("get")
            .expect("ships");
        for (base, deny, column) in [
            ("no-such", Some("claude-summary"), "base_policy_ref"),
            ("summary", Some("no-such"), "deny_set_ref"),
            ("summary.toml", Some("claude-summary"), "base_policy_ref"),
            ("summary", Some(""), "deny_set_ref"),
        ] {
            let mut bad = route.clone();
            bad.base_policy_ref = base.to_owned();
            bad.deny_set_ref = deny.map(str::to_owned);
            match db.routes_set(&bad).await {
                Err(e @ SettingsError::UnknownLagomAsset { .. }) => {
                    assert!(e.to_string().contains(column), "{e}");
                    assert!(e.is_declaration_refusal());
                }
                other => panic!("{base} / {deny:?}: expected UnknownLagomAsset, got {other:?}"),
            }
        }
        assert_eq!(
            db.routes_get("enrichment").await.expect("get").as_ref(),
            Some(&route)
        );
    }

    /// Only the exact relative refs earlier releases shipped map to a name; a
    /// shipped file name in any other directory may be the user's own copy.
    #[test]
    fn only_a_shipped_relative_ref_maps_to_its_shipped_name() {
        let shipped = vec!["summary".to_owned(), "claude-summary".to_owned()];
        for (kind, reference, want) in [
            (LagomAsset::Policy, "summary.toml", Some("summary")),
            (
                LagomAsset::DenySet,
                "deny/claude-summary.toml",
                Some("claude-summary"),
            ),
            (LagomAsset::Policy, "packaging/lagom/summary.toml", None),
            (LagomAsset::Policy, "/abs/summary.toml", None),
            (LagomAsset::Policy, "deny/summary.toml", None),
            (LagomAsset::DenySet, "claude-summary.toml", None),
            (LagomAsset::DenySet, "/abs/deny/claude-summary.toml", None),
            (LagomAsset::DenySet, "mine/deny/claude-summary.toml", None),
            (LagomAsset::Policy, "/abs/custom.toml", None),
            (LagomAsset::Policy, "summary", None),
            (LagomAsset::Policy, "summary.json", None),
        ] {
            assert_eq!(
                shipped_name_of_ref(kind, reference, &shipped).as_deref(),
                want,
                "{kind} {reference}"
            );
        }
    }
}
