//! The `prompt_profiles` repo: a PROFILE is a named, ordered list of prompt
//! COMPONENTS (DL-378 item 3), and a component is a `prompt_groups` row.
//!
//! Every name is the user's, keyed through [`ProfileName`]. A profile may name
//! only components that exist, and a component a profile names cannot be
//! deleted (see [`crate::GroupDeleteError::NamedByProfiles`]): each check runs in
//! the same `IMMEDIATE` transaction as its write, so the two refusals cannot
//! race past each other.
//!
//! The list is stored exactly as declared. When two components in one profile
//! supply a body for the same kind is an OPEN ruling, so nothing here reads the
//! list for bodies.

use libsql::{Row, Transaction, TransactionBehavior, Value};
use thiserror::Error;
use time::OffsetDateTime;

use crate::retry::{begin_with_lock_retry, execute_with_lock_retry};
use crate::util::{self, Listing, list_drained};
use crate::{ProfileName, SealDriverError, SettingsDb, SettingsError};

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
    /// Storage, reconstruction or contention failure.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

const PROFILE_COLUMNS: &str = "uuid, name, description, components, created_at, updated_at";

/// Refuses an empty list, a repeated name, then any name `prompt_groups` does
/// not hold.
async fn check_components(
    tx: &Transaction,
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
        let mut rows = tx
            .query(
                "SELECT 1 FROM prompt_groups WHERE name = ?1",
                [Value::Text(component.as_str().to_owned())],
            )
            .await
            .seal()?;
        if rows.next().await.seal()?.is_none() {
            missing.push(component.clone());
        }
    }
    if missing.is_empty() {
        Ok(())
    } else {
        Err(PromptProfileError::UnknownComponents {
            name: name.clone(),
            missing,
        })
    }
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

async fn profile_present(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM prompt_profiles WHERE name = ?1",
            [Value::Text(name.as_str().to_owned())],
        )
        .await
        .seal()?;
    Ok(rows.next().await.seal()?.is_some())
}

async fn commit(tx: Transaction) -> Result<(), SettingsError> {
    // COMMIT upgrades to EXCLUSIVE; a concurrent reader refuses it, so it
    // acquires through the shared budget.
    execute_with_lock_retry(|| tx.execute("COMMIT", ()), |_| std::future::ready(())).await?;
    Ok(())
}

impl SettingsDb {
    /// Stores a new profile.
    ///
    /// # Errors
    /// [`PromptProfileError::AlreadyExists`], [`PromptProfileError::NoComponents`],
    /// [`PromptProfileError::DuplicateComponent`],
    /// [`PromptProfileError::UnknownComponents`], or storage failures.
    pub async fn profile_create(
        &self,
        name: &ProfileName,
        description: &Description,
        components: &[ProfileName],
    ) -> Result<PromptProfile, PromptProfileError> {
        let now = util::now_rfc3339()?;
        let tx = begin_with_lock_retry(self.conn(), TransactionBehavior::Immediate, |_| {
            std::future::ready(())
        })
        .await?;
        if profile_present(&tx, name).await? {
            return Err(PromptProfileError::AlreadyExists { name: name.clone() });
        }
        check_components(&tx, name, components).await?;
        tx.execute(
            "INSERT INTO prompt_profiles (name, description, components, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)",
            [
                Value::Text(name.as_str().to_owned()),
                Value::Text(description.as_str().to_owned()),
                Value::Text(components_json(components)?),
                Value::Text(now),
            ],
        )
        .await
        .seal()?;
        commit(tx).await?;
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
        match rows.next().await.seal()? {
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
    /// and `created_at`.
    ///
    /// # Errors
    /// [`PromptProfileError::NotFound`], [`PromptProfileError::NoComponents`],
    /// [`PromptProfileError::DuplicateComponent`],
    /// [`PromptProfileError::UnknownComponents`], or storage failures.
    pub async fn profile_update(
        &self,
        name: &ProfileName,
        description: &Description,
        components: &[ProfileName],
    ) -> Result<PromptProfile, PromptProfileError> {
        let now = util::now_rfc3339()?;
        let tx = begin_with_lock_retry(self.conn(), TransactionBehavior::Immediate, |_| {
            std::future::ready(())
        })
        .await?;
        if !profile_present(&tx, name).await? {
            return Err(PromptProfileError::NotFound { name: name.clone() });
        }
        check_components(&tx, name, components).await?;
        tx.execute(
            "UPDATE prompt_profiles SET description = ?2, components = ?3, updated_at = ?4
             WHERE name = ?1",
            [
                Value::Text(name.as_str().to_owned()),
                Value::Text(description.as_str().to_owned()),
                Value::Text(components_json(components)?),
                Value::Text(now),
            ],
        )
        .await
        .seal()?;
        commit(tx).await?;
        self.profile_get(name).await
    }

    /// Deletes a profile; `Ok(false)` when none was stored. The components it
    /// named are untouched.
    ///
    /// # Errors
    /// Contention past the budget or driver failures.
    pub async fn profile_delete(&self, name: &ProfileName) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(name.as_str().to_owned())];
        let affected = execute_with_lock_retry(
            || {
                self.conn().execute(
                    "DELETE FROM prompt_profiles WHERE name = ?1",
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
pub(crate) async fn profiles_naming(
    tx: &Transaction,
    component: &ProfileName,
) -> Result<Vec<ProfileName>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT DISTINCT p.name FROM prompt_profiles p, json_each(p.components) c
             WHERE c.value = ?1 ORDER BY p.name",
            [Value::Text(component.as_str().to_owned())],
        )
        .await
        .seal()?;
    let mut names = Vec::new();
    while let Some(row) = rows.next().await.seal()? {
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
            db.group_create_described(&name(n), &describe(&format!("{n} prompts")))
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
            .profile_update(&name("my-repo"), &describe("Books first."), &reordered)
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
            .profile_create(&name("p"), &describe("first"), &[name("rust")])
            .await
            .expect("create");

        assert!(matches!(
            db.profile_create(&name("p"), &describe("again"), &[]).await,
            Err(PromptProfileError::AlreadyExists { .. })
        ));
        match db
            .profile_create(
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
            .profile_update(&name("p"), &describe("dup"), &[name("rust"), name("rust")])
            .await
        {
            Err(PromptProfileError::DuplicateComponent { component, .. }) => {
                assert_eq!(component, name("rust"));
            }
            other => panic!("a repeated component must refuse, got {other:?}"),
        }
        assert!(matches!(
            db.profile_update(&name("absent"), &describe("x"), &[])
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
            .profile_create(&name("empty"), &describe("nothing"), &[])
            .await
        {
            Err(PromptProfileError::NoComponents { name: n }) => assert_eq!(n, name("empty")),
            other => panic!("an empty profile must refuse, got {other:?}"),
        }
        assert!(db.profile_list(None).await.expect("list").items.is_empty());

        let kept = db
            .profile_create(&name("empty"), &describe("one"), &[name("rust")])
            .await
            .expect("one component is enough");
        match db
            .profile_update(&name("empty"), &describe("emptied"), &[])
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
