//! The `prompt_profiles` repo: a PROFILE is a named, ordered list of prompt
//! COMPONENTS (DL-378 item 3), and a component is a `prompt_groups` row.
//!
//! Every name is the user's, keyed through [`ProfileName`]. A profile may name
//! only components that exist, and a component a profile names cannot be
//! deleted (see [`crate::GroupDeleteError::NamedByProfiles`]): each check runs in
//! the same `IMMEDIATE` transaction as its write, so the two refusals cannot
//! race past each other.
//!
//! The list is stored exactly as declared. Two components that would each give
//! the profile a body for the same kind and action are refused at create and
//! update, naming both (DL-383 item 2), so a profile is never WRITTEN holding
//! two answers to one lookup. A body written into a component a stored profile
//! already names is checked against that profile the same way, so the clash
//! cannot arrive from the body side either.
//!
//! A body counts whether it is a row or a shipped body standing beneath the
//! rows, because ingest resolves both: a check over rows alone would pass a
//! clash with every shipped body nothing ever copied into a row.

use std::collections::BTreeSet;

use thiserror::Error;
use time::OffsetDateTime;

use crate::db::{Query, Row, Transaction, TransactionBehavior, Value};
use crate::prompt_seed::{component_present, shipped_layer_on};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry, count_returned_with_lock_retry};
use crate::util::{self, Listing, list_drained};
use crate::{
    ComponentSeed, ProfileName, SealDriverError, SettingsDb, SettingsError, ShippedPromptLayer,
};

/// Why a string cannot be a description.
#[derive(Debug, Error, PartialEq, Eq, Clone)]
pub enum DescriptionError {
    /// Nothing visible: empty, whitespace, or only invisible characters.
    #[error("a description must say what it is for; {input:?} shows nothing")]
    Blank {
        /// The rejected input, exactly as supplied.
        input: String,
    },
}

/// A short, plain statement of what a component or profile is for.
///
/// Built only by [`Description::parse`], which applies [`ProfileName`]'s own
/// visibility rule: a description a reader cannot see is no description.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Description(String);

impl Description {
    /// NFC-normalizes and trims `raw`, refusing text with nothing visible.
    ///
    /// # Errors
    /// [`DescriptionError::Blank`].
    pub fn parse(raw: &str) -> Result<Self, DescriptionError> {
        ProfileName::parse(raw)
            .map(|visible| Self(visible.as_str().to_owned()))
            .map_err(|_| DescriptionError::Blank {
                input: raw.to_owned(),
            })
    }

    /// The stored text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for Description {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Reads a stored description; the empty string is a row that predates the
/// column, so it is MISSING rather than corrupt. `row` names the row in the
/// refusal, so a hand-edited one can be found and fixed.
pub(crate) fn stored_description(
    table: &str,
    row: &str,
    raw: &str,
) -> Result<Option<Description>, SettingsError> {
    if raw.is_empty() {
        return Ok(None);
    }
    Description::parse(raw).map(Some).map_err(|_| {
        SettingsError::CorruptRow(format!(
            "{table} row {row:?}: stored description {raw:?} shows nothing"
        ))
    })
}

/// One `prompt_profiles` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptProfile {
    /// The row's uuid, stable across updates.
    pub uuid: String,
    /// The declared name.
    pub name: ProfileName,
    /// What the profile is for.
    pub description: Description,
    /// Component names, in the declared order.
    pub components: Vec<ProfileName>,
    /// First write (UTC).
    pub created_at: OffsetDateTime,
    /// Last write (UTC).
    pub updated_at: OffsetDateTime,
}

/// Why a profile call failed.
#[derive(Debug, Error)]
pub enum PromptProfileError {
    /// No profile of this name.
    #[error("no prompt profile named {name:?}")]
    NotFound {
        /// The name looked up.
        name: ProfileName,
    },
    /// A create targeted a name already taken.
    #[error("a prompt profile named {name:?} already exists")]
    AlreadyExists {
        /// The name the create used.
        name: ProfileName,
    },
    /// The list names components that do not exist.
    #[error("profile {name:?} names components that do not exist: {missing:?}")]
    UnknownComponents {
        /// The profile being written.
        name: ProfileName,
        /// Every missing component, in list order.
        missing: Vec<ProfileName>,
    },
    /// The list is empty, so the profile could serve no kind.
    #[error("profile {name:?} names no components; add at least one")]
    NoComponents {
        /// The profile being written.
        name: ProfileName,
    },
    /// The list names one component twice.
    #[error("profile {name:?} names component {component:?} more than once")]
    DuplicateComponent {
        /// The profile being written.
        name: ProfileName,
        /// The repeated component.
        component: ProfileName,
    },
    /// Two or more of the listed components hold a body for the same kind and
    /// action (DL-383 item 2).
    #[error("{}", overlap_message(name, overlaps))]
    OverlappingBodies {
        /// The profile being written.
        name: ProfileName,
        /// Every clashing coordinate, ordered by kind then action.
        overlaps: Vec<BodyOverlap>,
    },
    /// Storage, reconstruction or contention failure.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

/// One kind-and-action a profile would serve from more than one component.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BodyOverlap {
    /// The kind both bodies are for.
    pub node_type: String,
    /// The action both bodies are for.
    pub action: String,
    /// Every component holding a body here, in the profile's order.
    pub components: Vec<ProfileName>,
}

fn overlap_message(name: &ProfileName, overlaps: &[BodyOverlap]) -> String {
    let clashes = overlaps
        .iter()
        .map(|o| {
            let holders = o
                .components
                .iter()
                .map(|c| format!("{:?}", c.as_str()))
                .collect::<Vec<_>>()
                .join(" and ");
            format!("{} / {} from {holders}", o.node_type, o.action)
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "profile {:?} would have two bodies for one kind: {clashes}. Delete one of the \
         bodies, or leave one of the components out.",
        name.as_str()
    )
}

/// One stored profile a body write would give two bodies for one kind.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProfileClash {
    /// The profile.
    pub profile: ProfileName,
    /// Every component that would then hold a body there, in the profile's
    /// order, the written one included.
    pub components: Vec<ProfileName>,
}

pub(crate) fn clash_message(
    group: &str,
    node_type: &str,
    action: &str,
    clashes: &[ProfileClash],
) -> String {
    let broken = clashes
        .iter()
        .map(|c| {
            let holders = c
                .components
                .iter()
                .map(|n| format!("{:?}", n.as_str()))
                .collect::<Vec<_>>()
                .join(" and ");
            format!("{:?} (from {holders})", c.profile.as_str())
        })
        .collect::<Vec<_>>()
        .join("; ");
    format!(
        "a {node_type} / {action} body in {group:?} would give profile {broken} two bodies for \
         one kind. Delete the other body, or leave one of the components out of the profile."
    )
}

/// Every stored profile naming `group` in which another listed component
/// already holds a body at `(node_type, action)`, as a row or as a shipped body
/// standing beneath the rows in `layer`.
///
/// Read in the caller's transaction, so a profile or body written by a rival
/// between this read and the body write cannot slip past it.
pub(crate) fn body_clashes(
    tx: &Transaction,
    layer: &ShippedPromptLayer,
    group: &ProfileName,
    node_type: &str,
    action: &str,
) -> Result<Vec<ProfileClash>, SettingsError> {
    let rows = tx
        .query(
            "SELECT name, components FROM prompt_profiles
             WHERE EXISTS (SELECT 1 FROM json_each(prompt_profiles.components) WHERE value = ?1)
             ORDER BY name",
            [Value::Text(group.as_str().to_owned())],
        )
        .seal()?;
    let mut profiles = Vec::new();
    for row in rows {
        let name: String = row.get(0).seal()?;
        let components: String = row.get(1).seal()?;
        let corrupt =
            |what: &str| SettingsError::CorruptRow(format!("prompt_profiles row {name:?}: {what}"));
        let raw: Vec<String> = serde_json::from_str(&components)
            .map_err(|_| corrupt("components is not a name list"))?;
        let listed = raw
            .iter()
            .map(|c| ProfileName::parse(c).map_err(|_| corrupt("unusable component name")))
            .collect::<Result<Vec<_>, _>>()?;
        let profile = ProfileName::parse(&name).map_err(|_| corrupt("unusable name"))?;
        profiles.push((profile, listed));
    }

    let mut clashes = Vec::new();
    for (profile, listed) in profiles {
        let held = tx
            .query(
                "SELECT prompt_group FROM prompt_templates
                 WHERE node_type = ?1 AND action = ?2 AND prompt_group != ?3
                   AND prompt_group IN (SELECT value FROM json_each(?4))",
                [
                    Value::Text(node_type.to_owned()),
                    Value::Text(action.to_owned()),
                    Value::Text(group.as_str().to_owned()),
                    Value::Text(components_json(&listed)?),
                ],
            )
            .seal()?;
        let mut holders = std::collections::BTreeSet::new();
        for row in held {
            let holder: String = row.get(0).seal()?;
            holders.insert(holder);
        }
        for (holder, body) in &layer.bodies {
            if holder != group
                && body.node_type == node_type
                && body.action == action
                && listed.contains(holder)
            {
                holders.insert(holder.as_str().to_owned());
            }
        }
        if holders.is_empty() {
            continue;
        }
        let components = listed
            .into_iter()
            .filter(|c| c == group || holders.contains(c.as_str()))
            .collect();
        clashes.push(ProfileClash {
            profile,
            components,
        });
    }
    Ok(clashes)
}

const PROFILE_COLUMNS: &str = "uuid, name, description, components, created_at, updated_at";

/// Refuses an empty list, a repeated name, any name that is not a component
/// (stored, or shipped and standing in `layer`), then any kind-and-action two
/// of the listed components both serve.
fn check_components(
    tx: &Transaction,
    layer: &ShippedPromptLayer,
    name: &ProfileName,
    components: &[ProfileName],
) -> Result<(), PromptProfileError> {
    if components.is_empty() {
        return Err(PromptProfileError::NoComponents { name: name.clone() });
    }
    let mut seen = std::collections::BTreeSet::new();
    for component in components {
        if !seen.insert(component) {
            return Err(PromptProfileError::DuplicateComponent {
                name: name.clone(),
                component: component.clone(),
            });
        }
    }
    let mut missing = Vec::new();
    for component in components {
        if !component_present(tx, layer, component)? {
            missing.push(component.clone());
        }
    }
    if !missing.is_empty() {
        return Err(PromptProfileError::UnknownComponents {
            name: name.clone(),
            missing,
        });
    }
    let overlaps = body_overlaps(tx, layer, components)?;
    if overlaps.is_empty() {
        Ok(())
    } else {
        Err(PromptProfileError::OverlappingBodies {
            name: name.clone(),
            overlaps,
        })
    }
}

/// Every kind-and-action more than one of `components` holds a body for, as a
/// row or as a shipped body standing beneath the rows in `layer`.
///
/// Read in the caller's transaction, so a body written by a rival between
/// this read and the profile write cannot slip past it.
pub(crate) fn body_overlaps(
    tx: &Transaction,
    layer: &ShippedPromptLayer,
    components: &[ProfileName],
) -> Result<Vec<BodyOverlap>, SettingsError> {
    let rows = tx
        .query(
            "SELECT node_type, action, prompt_group FROM prompt_templates
             WHERE prompt_group IN (SELECT value FROM json_each(?1))",
            [Value::Text(components_json(components)?)],
        )
        .seal()?;
    // A set per coordinate: a body a seeding pass has just written is both a
    // row and still in the layer it read first, and is one holder, not two.
    let mut holders: std::collections::BTreeMap<(String, String), BTreeSet<usize>> =
        std::collections::BTreeMap::new();
    for row in rows {
        let node_type: String = row.get(0).seal()?;
        let action: String = row.get(1).seal()?;
        let group: String = row.get(2).seal()?;
        // The query matched this exact spelling out of the list, so it is there.
        let position = components
            .iter()
            .position(|c| c.as_str() == group)
            .ok_or_else(|| {
                SettingsError::CorruptRow(format!(
                    "prompt_templates row for group {group:?} matched no listed component"
                ))
            })?;
        holders
            .entry((node_type, action))
            .or_default()
            .insert(position);
    }
    for (group, body) in &layer.bodies {
        if let Some(position) = components.iter().position(|c| c == group) {
            holders
                .entry((body.node_type.clone(), body.action.clone()))
                .or_default()
                .insert(position);
        }
    }
    Ok(holders
        .into_iter()
        .filter(|(_, held)| held.len() > 1)
        .map(|((node_type, action), held)| BodyOverlap {
            node_type,
            action,
            components: held.into_iter().map(|i| components[i].clone()).collect(),
        })
        .collect())
}

/// The ordered list as the stored JSON array.
pub(crate) fn components_json(components: &[ProfileName]) -> Result<String, SettingsError> {
    Ok(serde_json::to_string(
        &components
            .iter()
            .map(ProfileName::as_str)
            .collect::<Vec<_>>(),
    )?)
}

fn profile_present(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM prompt_profiles WHERE name = ?1",
            [Value::Text(name.as_str().to_owned())],
        )
        .seal()?;
    Ok(rows.next().is_some())
}

impl SettingsDb {
    /// Stores a new profile. `shipped` is the shipped prompt definitions
    /// standing beneath the rows: a shipped component counts as existing, and
    /// a shipped body counts as held, exactly as ingest resolves them.
    ///
    /// # Errors
    /// [`PromptProfileError::AlreadyExists`], [`PromptProfileError::NoComponents`],
    /// [`PromptProfileError::DuplicateComponent`],
    /// [`PromptProfileError::UnknownComponents`],
    /// [`PromptProfileError::OverlappingBodies`], or storage failures.
    pub async fn profile_create(
        &self,
        shipped: &[ComponentSeed],
        name: &ProfileName,
        description: &Description,
        components: &[ProfileName],
    ) -> Result<PromptProfile, PromptProfileError> {
        let now = util::now_rfc3339()?;
        let (shipped, created, description, components) = (
            shipped.to_vec(),
            name.clone(),
            description.clone(),
            components.to_vec(),
        );
        self.conn()
            .with_conn(move |conn| {
                let name = &created;
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if profile_present(&tx, name)? {
                    return Err(PromptProfileError::AlreadyExists { name: name.clone() });
                }
                let layer = shipped_layer_on(&tx, &shipped)?;
                check_components(&tx, &layer, name, &components)?;
                tx.execute(
                    "INSERT INTO prompt_profiles
                         (name, description, components, created_at, updated_at)
                     VALUES (?1, ?2, ?3, ?4, ?4)",
                    [
                        Value::Text(name.as_str().to_owned()),
                        Value::Text(description.as_str().to_owned()),
                        Value::Text(components_json(&components)?),
                        Value::Text(now),
                    ],
                )
                .seal()?;
                Ok(commit_with_lock_retry(tx)?)
            })
            .await?;
        self.profile_get(name).await
    }

    /// Fetches one profile.
    ///
    /// # Errors
    /// [`PromptProfileError::NotFound`], or reconstruction/driver failures.
    pub async fn profile_get(
        &self,
        name: &ProfileName,
    ) -> Result<PromptProfile, PromptProfileError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {PROFILE_COLUMNS} FROM prompt_profiles WHERE name = ?1"),
                [Value::Text(name.as_str().to_owned())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(row_to_profile(&row)?),
            None => Err(PromptProfileError::NotFound { name: name.clone() }),
        }
    }

    /// Lists every profile, ascending by name. An explicit `limit` is
    /// truncation and is REPORTED.
    ///
    /// # Errors
    /// Contention past the budget, reconstruction, or driver failures.
    pub async fn profile_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<PromptProfile>, SettingsError> {
        list_drained(
            self.conn(),
            &format!("SELECT {PROFILE_COLUMNS} FROM prompt_profiles ORDER BY name"),
            limit,
            row_to_profile,
        )
        .await
    }

    /// Replaces a profile's description and component list, keeping its uuid
    /// and `created_at`. `shipped` is read as in [`Self::profile_create`].
    ///
    /// # Errors
    /// [`PromptProfileError::NotFound`], [`PromptProfileError::NoComponents`],
    /// [`PromptProfileError::DuplicateComponent`],
    /// [`PromptProfileError::UnknownComponents`],
    /// [`PromptProfileError::OverlappingBodies`], or storage failures.
    pub async fn profile_update(
        &self,
        shipped: &[ComponentSeed],
        name: &ProfileName,
        description: &Description,
        components: &[ProfileName],
    ) -> Result<PromptProfile, PromptProfileError> {
        let now = util::now_rfc3339()?;
        let (shipped, updated, description, components) = (
            shipped.to_vec(),
            name.clone(),
            description.clone(),
            components.to_vec(),
        );
        self.conn()
            .with_conn(move |conn| {
                let name = &updated;
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if !profile_present(&tx, name)? {
                    return Err(PromptProfileError::NotFound { name: name.clone() });
                }
                let layer = shipped_layer_on(&tx, &shipped)?;
                check_components(&tx, &layer, name, &components)?;
                tx.execute(
                    "UPDATE prompt_profiles
                        SET description = ?2, components = ?3, updated_at = ?4
                      WHERE name = ?1",
                    [
                        Value::Text(name.as_str().to_owned()),
                        Value::Text(description.as_str().to_owned()),
                        Value::Text(components_json(&components)?),
                        Value::Text(now),
                    ],
                )
                .seal()?;
                Ok(commit_with_lock_retry(tx)?)
            })
            .await?;
        self.profile_get(name).await
    }

    /// Deletes a profile; `Ok(false)` when none was stored. The components it
    /// named are untouched.
    ///
    /// # Errors
    /// Contention past the budget or driver failures.
    pub async fn profile_delete(&self, name: &ProfileName) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(name.as_str().to_owned())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM prompt_profiles WHERE name = ?1 RETURNING name",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }
}

/// Every profile naming `component`, ascending — the refusal a component
/// delete owes.
pub(crate) fn profiles_naming(
    tx: &Transaction,
    component: &ProfileName,
) -> Result<Vec<ProfileName>, SettingsError> {
    let rows = tx
        .query(
            "SELECT DISTINCT p.name FROM prompt_profiles p, json_each(p.components) c
             WHERE c.value = ?1 ORDER BY p.name",
            [Value::Text(component.as_str().to_owned())],
        )
        .seal()?;
    let mut names = Vec::new();
    for row in rows {
        let raw: String = row.get(0).seal()?;
        names.push(ProfileName::parse(&raw).map_err(|_| {
            SettingsError::CorruptRow("prompt_profiles row has an unusable name".to_owned())
        })?);
    }
    Ok(names)
}

fn row_to_profile(row: &Row) -> Result<PromptProfile, SettingsError> {
    let uuid: String = row.get(0).seal()?;
    let name: String = row.get(1).seal()?;
    let corrupt =
        |what: &str| SettingsError::CorruptRow(format!("prompt_profiles row {name:?}: {what}"));
    let description: String = row.get(2).seal()?;
    let components: String = row.get(3).seal()?;
    let created_at: String = row.get(4).seal()?;
    let updated_at: String = row.get(5).seal()?;
    let raw: Vec<String> =
        serde_json::from_str(&components).map_err(|_| corrupt("components is not a name list"))?;
    Ok(PromptProfile {
        uuid,
        name: ProfileName::parse(&name).map_err(|_| corrupt("unusable name"))?,
        description: Description::parse(&description).map_err(|_| corrupt("blank description"))?,
        components: raw
            .iter()
            .map(|c| ProfileName::parse(c).map_err(|_| corrupt("unusable component name")))
            .collect::<Result<_, _>>()?,
        created_at: util::parse_rfc3339(&created_at)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn name(raw: &str) -> ProfileName {
        ProfileName::parse(raw).expect("name")
    }

    fn describe(raw: &str) -> Description {
        Description::parse(raw).expect("description")
    }

    async fn with_components(names: &[&str]) -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for n in names {
            db.group_create_described(&[], &name(n), &describe(&format!("{n} prompts")))
                .await
                .expect("component");
        }
        db
    }

    /// Create, get, list, update, delete. The order is the declared one, not
    /// alphabetical; the uuid and `created_at` survive an update.
    #[tokio::test]
    async fn a_profile_round_trips_its_description_and_ordered_components() {
        let db = with_components(&["rust", "markdown", "book"]).await;
        let order = vec![name("rust"), name("markdown"), name("book")];

        let created = db
            .profile_create(
                &[],
                &name("my-repo"),
                &describe("Rust code and its docs."),
                &order,
            )
            .await
            .expect("create");
        assert_eq!(created.components, order, "order is the declared one");
        assert_eq!(created.description, describe("Rust code and its docs."));
        assert_eq!(
            db.profile_get(&name("my-repo")).await.expect("get"),
            created
        );

        let listing = db.profile_list(None).await.expect("list");
        assert!(!listing.truncated);
        assert_eq!(listing.items, vec![created.clone()]);

        let reordered = vec![name("book"), name("rust")];
        let updated = db
            .profile_update(&[], &name("my-repo"), &describe("Books first."), &reordered)
            .await
            .expect("update");
        assert_eq!(updated.components, reordered);
        assert_eq!(updated.description, describe("Books first."));
        assert_eq!(updated.uuid, created.uuid, "an update re-minted the uuid");
        assert_eq!(updated.created_at, created.created_at);

        assert!(db.profile_delete(&name("my-repo")).await.expect("delete"));
        assert!(matches!(
            db.profile_get(&name("my-repo")).await,
            Err(PromptProfileError::NotFound { .. })
        ));
        assert!(
            !db.profile_delete(&name("my-repo"))
                .await
                .expect("re-delete")
        );
    }

    /// Every refusal leaves the store as it was: a taken name, an absent
    /// component (all of them named), a repeated component, an absent profile.
    #[tokio::test]
    async fn a_bad_profile_write_is_refused_and_writes_nothing() {
        let db = with_components(&["rust"]).await;
        let first = db
            .profile_create(&[], &name("p"), &describe("first"), &[name("rust")])
            .await
            .expect("create");

        assert!(matches!(
            db.profile_create(&[], &name("p"), &describe("again"), &[])
                .await,
            Err(PromptProfileError::AlreadyExists { .. })
        ));
        match db
            .profile_create(
                &[],
                &name("q"),
                &describe("q"),
                &[name("ghost"), name("rust"), name("phantom")],
            )
            .await
        {
            Err(PromptProfileError::UnknownComponents { name: n, missing }) => {
                assert_eq!(n, name("q"));
                assert_eq!(missing, vec![name("ghost"), name("phantom")]);
            }
            other => panic!("an absent component must refuse, got {other:?}"),
        }
        match db
            .profile_update(
                &[],
                &name("p"),
                &describe("dup"),
                &[name("rust"), name("rust")],
            )
            .await
        {
            Err(PromptProfileError::DuplicateComponent { component, .. }) => {
                assert_eq!(component, name("rust"));
            }
            other => panic!("a repeated component must refuse, got {other:?}"),
        }
        assert!(matches!(
            db.profile_update(&[], &name("absent"), &describe("x"), &[])
                .await,
            Err(PromptProfileError::NotFound { .. })
        ));

        let listing = db.profile_list(None).await.expect("list");
        assert_eq!(listing.items, vec![first], "a refusal changed the store");
    }

    /// A profile with no components serves no kind: refused on create and on
    /// update, and by the table for a raw insert. The one-component control on
    /// the same name proves the refusal is the emptiness, not the name.
    #[tokio::test]
    async fn a_profile_with_no_components_is_refused() {
        let db = with_components(&["rust"]).await;
        match db
            .profile_create(&[], &name("empty"), &describe("nothing"), &[])
            .await
        {
            Err(PromptProfileError::NoComponents { name: n }) => assert_eq!(n, name("empty")),
            other => panic!("an empty profile must refuse, got {other:?}"),
        }
        assert!(db.profile_list(None).await.expect("list").items.is_empty());

        let kept = db
            .profile_create(&[], &name("empty"), &describe("one"), &[name("rust")])
            .await
            .expect("one component is enough");
        match db
            .profile_update(&[], &name("empty"), &describe("emptied"), &[])
            .await
        {
            Err(PromptProfileError::NoComponents { name: n }) => assert_eq!(n, name("empty")),
            other => panic!("emptying a profile must refuse, got {other:?}"),
        }
        assert_eq!(db.profile_get(&name("empty")).await.expect("get"), kept);

        db.conn()
            .execute(
                "INSERT INTO prompt_profiles (name, description, components, created_at, updated_at)
                 VALUES ('raw', 'ok', '[]', 't', 't')",
                (),
            )
            .await
            .expect_err("the table must refuse an empty component list");
    }

    /// Components `rust` and `markdown` both hold a `code.function` summarize
    /// body; `docs` holds only a critique body for that kind.
    async fn with_overlapping_bodies() -> SettingsDb {
        let db = with_components(&["rust", "markdown", "docs"]).await;
        for component in ["rust", "markdown"] {
            db.prompt_upsert(
                &[],
                &name(component),
                "code.function",
                "summarize",
                &format!("{component} body"),
            )
            .await
            .expect("body");
        }
        db.prompt_upsert(&[], &name("docs"), "code.function", "critique", "docs body")
            .await
            .expect("body");
        db
    }

    fn overlap(node_type: &str, action: &str, components: &[&str]) -> BodyOverlap {
        BodyOverlap {
            node_type: node_type.to_owned(),
            action: action.to_owned(),
            components: components.iter().map(|c| name(c)).collect(),
        }
    }

    /// DL-383 item 2: a profile whose components would give one kind two bodies
    /// is refused at create, naming both components in the profile's order, and
    /// nothing is stored. Removing the clash lets the SAME create through.
    #[tokio::test]
    async fn a_profile_giving_one_kind_two_bodies_is_refused_naming_both() {
        let db = with_overlapping_bodies().await;
        let clashing = [name("markdown"), name("docs"), name("rust")];

        let err = db
            .profile_create(&[], &name("mixed"), &describe("mixed"), &clashing)
            .await
            .expect_err("two bodies for one kind must refuse");
        match &err {
            PromptProfileError::OverlappingBodies { name: n, overlaps } => {
                assert_eq!(n, &name("mixed"));
                assert_eq!(
                    overlaps,
                    &vec![overlap("code.function", "summarize", &["markdown", "rust"])]
                );
            }
            other => panic!("expected OverlappingBodies, got {other:?}"),
        }
        let message = err.to_string();
        for part in ["mixed", "code.function", "summarize", "markdown", "rust"] {
            assert!(message.contains(part), "{part:?} missing from {message:?}");
        }
        assert!(db.profile_list(None).await.expect("list").items.is_empty());

        assert!(
            db.prompt_delete(&name("markdown"), "code.function", "summarize")
                .await
                .expect("delete the clash")
        );
        let created = db
            .profile_create(&[], &name("mixed"), &describe("mixed"), &clashing)
            .await
            .expect("with the clash gone the same create is allowed");
        assert_eq!(created.components, clashing.to_vec());
    }

    /// One kind under two DIFFERENT actions is two lookups, each with one body:
    /// no clash. The control that the refusal keys on the whole coordinate.
    #[tokio::test]
    async fn one_kind_under_two_actions_is_no_overlap() {
        let db = with_overlapping_bodies().await;
        db.profile_create(
            &[],
            &name("split"),
            &describe("split"),
            &[name("rust"), name("docs")],
        )
        .await
        .expect("summarize from rust, critique from docs");
    }

    /// An update that would bring in a clashing component is refused, and the
    /// stored profile is unchanged. Every component holding the coordinate is
    /// named, not only the first pair.
    #[tokio::test]
    async fn an_update_bringing_in_a_clash_is_refused_and_keeps_the_profile() {
        let db = with_overlapping_bodies().await;
        db.group_create_described(&[], &name("prose"), &describe("prose prompts"))
            .await
            .expect("component");
        db.prompt_upsert(
            &[],
            &name("prose"),
            "code.function",
            "summarize",
            "prose body",
        )
        .await
        .expect("body");
        let kept = db
            .profile_create(
                &[],
                &name("p"),
                &describe("p"),
                &[name("rust"), name("docs")],
            )
            .await
            .expect("create");

        match db
            .profile_update(
                &[],
                &name("p"),
                &describe("widened"),
                &[name("prose"), name("rust"), name("docs"), name("markdown")],
            )
            .await
        {
            Err(PromptProfileError::OverlappingBodies { name: n, overlaps }) => {
                assert_eq!(n, name("p"));
                assert_eq!(
                    overlaps,
                    vec![overlap(
                        "code.function",
                        "summarize",
                        &["prose", "rust", "markdown"]
                    )]
                );
            }
            other => panic!("expected OverlappingBodies, got {other:?}"),
        }
        assert_eq!(db.profile_get(&name("p")).await.expect("get"), kept);
    }

    /// DL-383 item 2 from the body side: a body written into a component a
    /// stored profile names, where another of that profile's components
    /// already holds a body for the same kind and action, is refused naming
    /// the profile and both components, and nothing is written. Controls: the
    /// same kind under another action, and replacing the holder's own body,
    /// are allowed; once the profile leaves the holder out, the same write is.
    #[tokio::test]
    async fn a_body_that_would_give_a_profile_two_bodies_is_refused() {
        let db = with_components(&["rust", "docs", "prose"]).await;
        db.prompt_upsert(
            &[],
            &name("rust"),
            "code.function",
            "summarize",
            "rust body",
        )
        .await
        .expect("body");
        db.profile_create(
            &[],
            &name("p"),
            &describe("p"),
            &[name("docs"), name("prose"), name("rust")],
        )
        .await
        .expect("create");

        let err = db
            .prompt_upsert(
                &[],
                &name("docs"),
                "code.function",
                "summarize",
                "docs body",
            )
            .await
            .expect_err("a second body for one kind in `p` must refuse");
        match &err {
            SettingsError::PromptBodyOverlap {
                prompt_group,
                node_type,
                action,
                clashes,
            } => {
                assert_eq!(prompt_group, "docs");
                assert_eq!(node_type, "code.function");
                assert_eq!(action, "summarize");
                assert_eq!(
                    clashes,
                    &vec![ProfileClash {
                        profile: name("p"),
                        components: vec![name("docs"), name("rust")],
                    }]
                );
            }
            other => panic!("expected PromptBodyOverlap, got {other:?}"),
        }
        assert!(err.is_declaration_refusal(), "the caller's write to fix");
        let message = err.to_string();
        for part in ["\"p\"", "code.function", "summarize", "docs", "rust"] {
            assert!(message.contains(part), "{part:?} missing from {message:?}");
        }
        assert!(matches!(
            db.prompt_get(&name("docs"), "code.function", "summarize")
                .await,
            Err(SettingsError::PromptNotFound { .. })
        ));

        db.prompt_upsert(
            &[],
            &name("docs"),
            "code.function",
            "critique",
            "docs critique",
        )
        .await
        .expect("another action is another lookup");
        db.prompt_upsert(
            &[],
            &name("rust"),
            "code.function",
            "summarize",
            "rust body v2",
        )
        .await
        .expect("the holder may replace its own body");

        db.profile_update(
            &[],
            &name("p"),
            &describe("p"),
            &[name("docs"), name("prose")],
        )
        .await
        .expect("leave the holder out");
        db.prompt_upsert(
            &[],
            &name("docs"),
            "code.function",
            "summarize",
            "docs body",
        )
        .await
        .expect("with the clash gone the same write is allowed");
    }

    /// A shipped `rust` component holding a `code.function` summarize body that
    /// was never copied into a row: it stands beneath the rows, as ingest reads it.
    fn shipped_rust() -> Vec<ComponentSeed> {
        vec![ComponentSeed {
            name: name("rust"),
            description: describe("shipped rust prompts"),
            bodies: vec![crate::BodySeed {
                node_type: "code.function".into(),
                action: "summarize".into(),
                template: "shipped rust body".into(),
            }],
        }]
    }

    /// DL-383 item 2 over the shipped layer, from the body side: a body added to
    /// a component AFTER a profile joins it with a shipped component holding a
    /// body for the same kind is refused, naming the profile and both
    /// components, and nothing is written. Removing the clash lets the SAME
    /// write through. The shipped component has no row at all, so a check over
    /// rows alone passes this write.
    #[tokio::test]
    async fn a_body_clashing_with_a_shipped_body_is_refused_naming_both() {
        let db = with_components(&["docs"]).await;
        let shipped = shipped_rust();
        assert!(
            db.group_get(&name("rust")).await.is_err(),
            "rust has no row"
        );

        match db
            .profile_create(
                &[],
                &name("q"),
                &describe("q"),
                &[name("docs"), name("rust")],
            )
            .await
        {
            Err(PromptProfileError::UnknownComponents { missing, .. }) => {
                assert_eq!(missing, vec![name("rust")]);
            }
            other => panic!("with no shipped layer, rust is no component: {other:?}"),
        }
        db.profile_create(
            &shipped,
            &name("p"),
            &describe("p"),
            &[name("docs"), name("rust")],
        )
        .await
        .expect("a shipped component standing beneath the rows is a component");

        let err = db
            .prompt_upsert(
                &shipped,
                &name("docs"),
                "code.function",
                "summarize",
                "docs body",
            )
            .await
            .expect_err("the shipped rust body already answers this kind in `p`");
        match &err {
            SettingsError::PromptBodyOverlap {
                prompt_group,
                node_type,
                action,
                clashes,
            } => {
                assert_eq!(prompt_group, "docs");
                assert_eq!(
                    (node_type.as_str(), action.as_str()),
                    ("code.function", "summarize")
                );
                assert_eq!(
                    clashes,
                    &vec![ProfileClash {
                        profile: name("p"),
                        components: vec![name("docs"), name("rust")],
                    }]
                );
            }
            other => panic!("expected PromptBodyOverlap, got {other:?}"),
        }
        let message = err.to_string();
        for part in [
            "\"p\"",
            "\"docs\"",
            "\"rust\"",
            "code.function",
            "summarize",
        ] {
            assert!(message.contains(part), "{part:?} missing from {message:?}");
        }
        assert!(
            db.prompt_get(&name("docs"), "code.function", "summarize")
                .await
                .is_err(),
            "a refused body still wrote a row"
        );

        db.profile_update(&shipped, &name("p"), &describe("p"), &[name("docs")])
            .await
            .expect("leave the shipped component out");
        db.prompt_upsert(
            &shipped,
            &name("docs"),
            "code.function",
            "summarize",
            "docs body",
        )
        .await
        .expect("with the clash gone the same write is allowed");
    }

    /// DL-383 item 2 over the shipped layer, from the profile side: a profile
    /// joining a user's row with a shipped body for the same kind is refused,
    /// naming both in the profile's order, and nothing is stored. A shipped body
    /// the user DELETED no longer stands, so once it is gone the same create is
    /// allowed — the control that the refusal reads the layer, not the seeds.
    #[tokio::test]
    async fn a_profile_joining_a_row_and_a_shipped_body_for_one_kind_is_refused() {
        let db = with_components(&["docs"]).await;
        let shipped = shipped_rust();
        db.prompt_upsert(
            &shipped,
            &name("docs"),
            "code.function",
            "summarize",
            "docs body",
        )
        .await
        .expect("no profile joins docs with rust yet");
        let clashing = [name("docs"), name("rust")];

        match db
            .profile_create(&shipped, &name("p"), &describe("p"), &clashing)
            .await
        {
            Err(PromptProfileError::OverlappingBodies { name: n, overlaps }) => {
                assert_eq!(n, name("p"));
                assert_eq!(
                    overlaps,
                    vec![overlap("code.function", "summarize", &["docs", "rust"])]
                );
            }
            other => panic!("expected OverlappingBodies, got {other:?}"),
        }
        assert!(db.profile_list(None).await.expect("list").items.is_empty());

        db.seed_prompt_defaults(&shipped, &[])
            .await
            .expect("seed the shipped rust");
        assert!(
            db.prompt_delete(&name("rust"), "code.function", "summarize")
                .await
                .expect("the user deletes the shipped body")
        );
        db.profile_create(&shipped, &name("p"), &describe("p"), &clashing)
            .await
            .expect("a deleted shipped body no longer stands, so the same create is allowed");
    }

    /// A hand-edited profile row fails loud NAMING the row.
    #[tokio::test]
    async fn a_corrupt_profile_row_is_named() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .execute(
                "INSERT INTO prompt_profiles (name, description, components, created_at, updated_at)
                 VALUES ('hand-edited', 'ok', '[\"   \"]', 't', 't')",
                (),
            )
            .await
            .expect("raw row");
        let err = db.profile_list(None).await.expect_err("corrupt row");
        assert!(
            matches!(&err, SettingsError::CorruptRow(m) if m.contains("\"hand-edited\"")),
            "{err:?}"
        );
    }

    /// Descriptions must show something, at the type AND at the table: a raw
    /// insert with a blank description is refused by the `CHECK`.
    #[tokio::test]
    async fn a_profile_without_a_description_cannot_exist() {
        for blank in ["", "   ", "\u{200B}\u{200B}"] {
            assert!(
                matches!(
                    Description::parse(blank),
                    Err(DescriptionError::Blank { .. })
                ),
                "{blank:?} was accepted"
            );
        }
        assert_eq!(describe("  Math books.  ").as_str(), "Math books.");

        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .execute(
                "INSERT INTO prompt_profiles (name, description, components, created_at, updated_at)
                 VALUES ('raw', '  ', '[]', 't', 't')",
                (),
            )
            .await
            .expect_err("the table must refuse a blank description");
        db.conn()
            .execute(
                "INSERT INTO prompt_profiles (name, description, components, created_at, updated_at)
                 VALUES ('raw', 'ok', '{}', 't', 't')",
                (),
            )
            .await
            .expect_err("the table must refuse a components value that is not a list");
    }
}
