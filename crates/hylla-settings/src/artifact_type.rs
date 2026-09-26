//! The artifact-type registry (DL-383 item 3): what an ingest says its
//! artifact IS, which kinds that covers, which prompt sets serve it, and the
//! prompt set a user declared for it.
//!
//! An OPEN registry: shipped types are seeded once per name as editable rows,
//! and a user declares their own. Nothing here is read as a default by an
//! ingest; the per-type prompt set is read only by a surface that shows it,
//! pre-filled and visible.

use std::collections::BTreeSet;

use libsql::{Row, Transaction, TransactionBehavior, Value};
use thiserror::Error;
use time::OffsetDateTime;

use crate::retry::{begin_with_lock_retry, execute_with_lock_retry};
use crate::seed::{SeedRow, seed_rows};
use crate::util::{self, Listing, list_drained};
use crate::{Description, ProfileName, SealDriverError, SettingsDb, SettingsError};

const SEED_ARTIFACT_TYPES: &str = include_str!("../seed/artifact_types.json");

/// One `artifact_types` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactType {
    /// The row's uuid, stable across updates.
    pub uuid: String,
    /// The declared name.
    pub name: ProfileName,
    /// What the type is for.
    pub description: Description,
    /// The language and format names this type covers, sorted.
    pub covers: Vec<String>,
    /// First write (UTC).
    pub created_at: OffsetDateTime,
    /// Last write (UTC).
    pub updated_at: OffsetDateTime,
}

/// Why an artifact-type call failed.
#[derive(Debug, Error)]
pub enum ArtifactTypeError {
    /// No type of this name.
    #[error("No artifact type is named \"{name}\".")]
    NotFound {
        /// The name looked up.
        name: ProfileName,
    },
    /// A create targeted a name already taken.
    #[error("An artifact type named \"{name}\" already exists.")]
    AlreadyExists {
        /// The name the create used.
        name: ProfileName,
    },
    /// The type covers nothing, so every ingest of it would refuse.
    #[error("Artifact type \"{name}\" covers nothing.\nName at least one language or format.")]
    NoCovers {
        /// The type being written.
        name: ProfileName,
    },
    /// A cover entry is not a lowercase name.
    #[error("Artifact type \"{name}\": {cover:?} is not a language or format name.")]
    BadCover {
        /// The type being written.
        name: ProfileName,
        /// The rejected entry.
        cover: String,
    },
    /// Prompt sets still serve this type, so deleting it would leave them
    /// naming nothing.
    #[error(
        "Artifact type \"{name}\" is still served by: {}.\nRemove it from those prompt sets first.",
        prompt_groups.iter().map(ProfileName::as_str).collect::<Vec<_>>().join(", ")
    )]
    ServedBy {
        /// The type.
        name: ProfileName,
        /// Every prompt set serving it.
        prompt_groups: Vec<ProfileName>,
    },
    /// A served-type list names types that do not exist.
    #[error(
        "No artifact type is named: {}.",
        names.iter().map(ProfileName::as_str).collect::<Vec<_>>().join(", ")
    )]
    UnknownTypes {
        /// Every missing type.
        names: Vec<ProfileName>,
    },
    /// The prompt set does not exist.
    #[error("No prompt set is named \"{name}\".")]
    UnknownPromptSet {
        /// The missing set.
        name: ProfileName,
    },
    /// The prompt set does not serve the type it was declared for.
    #[error("Prompt set \"{prompt_group}\" does not serve type \"{artifact_type}\".")]
    NotServed {
        /// The set.
        prompt_group: ProfileName,
        /// The type.
        artifact_type: ProfileName,
    },
    /// Storage, reconstruction or contention failure.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

const TYPE_COLUMNS: &str = "uuid, name, description, covers, created_at, updated_at";

/// Sorted, deduplicated covers, refusing an empty list or an entry that is not
/// a lowercase name of `a-z`, `0-9` and `-`.
fn checked_covers(name: &ProfileName, covers: &[String]) -> Result<Vec<String>, ArtifactTypeError> {
    let mut out = BTreeSet::new();
    for cover in covers {
        let trimmed = cover.trim();
        let ok = !trimmed.is_empty()
            && trimmed
                .chars()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-');
        if !ok {
            return Err(ArtifactTypeError::BadCover {
                name: name.clone(),
                cover: cover.clone(),
            });
        }
        out.insert(trimmed.to_owned());
    }
    if out.is_empty() {
        return Err(ArtifactTypeError::NoCovers { name: name.clone() });
    }
    Ok(out.into_iter().collect())
}

async fn commit(tx: Transaction) -> Result<(), SettingsError> {
    execute_with_lock_retry(|| tx.execute("COMMIT", ()), |_| std::future::ready(())).await?;
    Ok(())
}

async fn exists(tx: &Transaction, sql: &str, key: &str) -> Result<bool, SettingsError> {
    let mut rows = tx.query(sql, [Value::Text(key.to_owned())]).await.seal()?;
    Ok(rows.next().await.seal()?.is_some())
}

async fn type_present(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    exists(
        tx,
        "SELECT 1 FROM artifact_types WHERE name = ?1",
        name.as_str(),
    )
    .await
}

async fn group_present(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    exists(
        tx,
        "SELECT 1 FROM prompt_groups WHERE name = ?1",
        name.as_str(),
    )
    .await
}

fn parse_name(table: &str, raw: &str) -> Result<ProfileName, SettingsError> {
    ProfileName::parse(raw)
        .map_err(|_| SettingsError::CorruptRow(format!("{table} row {raw:?}: unusable name")))
}

impl SettingsDb {
    /// Stores a new artifact type.
    ///
    /// # Errors
    /// [`ArtifactTypeError::AlreadyExists`], [`ArtifactTypeError::NoCovers`],
    /// [`ArtifactTypeError::BadCover`], or storage failures.
    pub async fn artifact_type_create(
        &self,
        name: &ProfileName,
        description: &Description,
        covers: &[String],
    ) -> Result<ArtifactType, ArtifactTypeError> {
        let covers = checked_covers(name, covers)?;
        let now = util::now_rfc3339()?;
        let tx = begin_with_lock_retry(self.conn(), TransactionBehavior::Immediate, |_| {
            std::future::ready(())
        })
        .await?;
        if type_present(&tx, name).await? {
            return Err(ArtifactTypeError::AlreadyExists { name: name.clone() });
        }
        tx.execute(
            "INSERT INTO artifact_types (name, description, covers, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4)",
            [
                Value::Text(name.as_str().to_owned()),
                Value::Text(description.as_str().to_owned()),
                Value::Text(serde_json::to_string(&covers).map_err(SettingsError::from)?),
                Value::Text(now),
            ],
        )
        .await
        .seal()?;
        commit(tx).await?;
        self.artifact_type_get(name).await
    }

    /// Fetches one artifact type.
    ///
    /// # Errors
    /// [`ArtifactTypeError::NotFound`], or reconstruction/driver failures.
    pub async fn artifact_type_get(
        &self,
        name: &ProfileName,
    ) -> Result<ArtifactType, ArtifactTypeError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {TYPE_COLUMNS} FROM artifact_types WHERE name = ?1"),
                [Value::Text(name.as_str().to_owned())],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => Ok(row_to_type(&row)?),
            None => Err(ArtifactTypeError::NotFound { name: name.clone() }),
        }
    }

    /// Lists every artifact type, ascending by name. An explicit `limit` is
    /// truncation and is REPORTED.
    ///
    /// # Errors
    /// Contention past the budget, reconstruction, or driver failures.
    pub async fn artifact_type_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<ArtifactType>, SettingsError> {
        list_drained(
            self.conn(),
            &format!("SELECT {TYPE_COLUMNS} FROM artifact_types ORDER BY name"),
            limit,
            row_to_type,
        )
        .await
    }

    /// Replaces a type's description and covers, keeping its uuid and
    /// `created_at`.
    ///
    /// # Errors
    /// [`ArtifactTypeError::NotFound`], [`ArtifactTypeError::NoCovers`],
    /// [`ArtifactTypeError::BadCover`], or storage failures.
    pub async fn artifact_type_update(
        &self,
        name: &ProfileName,
        description: &Description,
        covers: &[String],
    ) -> Result<ArtifactType, ArtifactTypeError> {
        let covers = checked_covers(name, covers)?;
        let now = util::now_rfc3339()?;
        let tx = begin_with_lock_retry(self.conn(), TransactionBehavior::Immediate, |_| {
            std::future::ready(())
        })
        .await?;
        if !type_present(&tx, name).await? {
            return Err(ArtifactTypeError::NotFound { name: name.clone() });
        }
        tx.execute(
            "UPDATE artifact_types SET description = ?2, covers = ?3, updated_at = ?4
             WHERE name = ?1",
            [
                Value::Text(name.as_str().to_owned()),
                Value::Text(description.as_str().to_owned()),
                Value::Text(serde_json::to_string(&covers).map_err(SettingsError::from)?),
                Value::Text(now),
            ],
        )
        .await
        .seal()?;
        commit(tx).await?;
        self.artifact_type_get(name).await
    }

    /// Deletes a type; `Ok(false)` when none was stored. A type a prompt set
    /// serves is refused, naming every such set.
    ///
    /// # Errors
    /// [`ArtifactTypeError::ServedBy`], or storage failures.
    pub async fn artifact_type_delete(
        &self,
        name: &ProfileName,
    ) -> Result<bool, ArtifactTypeError> {
        let tx = begin_with_lock_retry(self.conn(), TransactionBehavior::Immediate, |_| {
            std::future::ready(())
        })
        .await?;
        if !type_present(&tx, name).await? {
            return Ok(false);
        }
        let mut rows = tx
            .query(
                "SELECT prompt_group FROM prompt_group_types WHERE artifact_type = ?1
                 ORDER BY prompt_group",
                [Value::Text(name.as_str().to_owned())],
            )
            .await
            .seal()?;
        let mut serving = Vec::new();
        while let Some(row) = rows.next().await.seal()? {
            let raw: String = row.get(0).seal()?;
            serving.push(parse_name("prompt_group_types", &raw)?);
        }
        drop(rows);
        if !serving.is_empty() {
            return Err(ArtifactTypeError::ServedBy {
                name: name.clone(),
                prompt_groups: serving,
            });
        }
        tx.execute(
            "DELETE FROM artifact_types WHERE name = ?1",
            [Value::Text(name.as_str().to_owned())],
        )
        .await
        .seal()?;
        commit(tx).await?;
        Ok(true)
    }

    /// The types `prompt_group` declares it serves, ascending. Empty for a set
    /// that declares none, which serves no ingest.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn prompt_group_types(
        &self,
        prompt_group: &ProfileName,
    ) -> Result<Vec<ProfileName>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT artifact_type FROM prompt_group_types WHERE prompt_group = ?1
                 ORDER BY artifact_type",
                [Value::Text(prompt_group.as_str().to_owned())],
            )
            .await
            .seal()?;
        let mut out = Vec::new();
        while let Some(row) = rows.next().await.seal()? {
            let raw: String = row.get(0).seal()?;
            out.push(parse_name("prompt_group_types", &raw)?);
        }
        Ok(out)
    }

    /// Replaces the types `prompt_group` serves. A per-type prompt set that
    /// named this set for a type it no longer serves is cleared with it.
    ///
    /// # Errors
    /// [`ArtifactTypeError::UnknownPromptSet`],
    /// [`ArtifactTypeError::UnknownTypes`], or storage failures.
    pub async fn prompt_group_types_set(
        &self,
        prompt_group: &ProfileName,
        types: &[ProfileName],
    ) -> Result<Vec<ProfileName>, ArtifactTypeError> {
        let tx = begin_with_lock_retry(self.conn(), TransactionBehavior::Immediate, |_| {
            std::future::ready(())
        })
        .await?;
        if !group_present(&tx, prompt_group).await? {
            return Err(ArtifactTypeError::UnknownPromptSet {
                name: prompt_group.clone(),
            });
        }
        let wanted: BTreeSet<&ProfileName> = types.iter().collect();
        let mut missing = Vec::new();
        for t in &wanted {
            if !type_present(&tx, t).await? {
                missing.push((*t).clone());
            }
        }
        if !missing.is_empty() {
            return Err(ArtifactTypeError::UnknownTypes { names: missing });
        }
        let group = || Value::Text(prompt_group.as_str().to_owned());
        tx.execute(
            "DELETE FROM prompt_group_types WHERE prompt_group = ?1",
            [group()],
        )
        .await
        .seal()?;
        for t in &wanted {
            tx.execute(
                "INSERT INTO prompt_group_types (prompt_group, artifact_type) VALUES (?1, ?2)",
                [group(), Value::Text(t.as_str().to_owned())],
            )
            .await
            .seal()?;
        }
        tx.execute(
            "DELETE FROM artifact_type_default_prompt WHERE prompt_group = ?1
             AND artifact_type NOT IN
                 (SELECT artifact_type FROM prompt_group_types WHERE prompt_group = ?1)",
            [group()],
        )
        .await
        .seal()?;
        commit(tx).await?;
        Ok(self.prompt_group_types(prompt_group).await?)
    }

    /// The prompt set the user declared for `artifact_type`, or `None`.
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn artifact_type_default_prompt(
        &self,
        artifact_type: &ProfileName,
    ) -> Result<Option<ProfileName>, SettingsError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT prompt_group FROM artifact_type_default_prompt WHERE artifact_type = ?1",
                [Value::Text(artifact_type.as_str().to_owned())],
            )
            .await
            .seal()?;
        match rows.next().await.seal()? {
            Some(row) => {
                let raw: String = row.get(0).seal()?;
                Ok(Some(parse_name("artifact_type_default_prompt", &raw)?))
            }
            None => Ok(None),
        }
    }

    /// Declares `prompt_group` as the user's prompt set for `artifact_type`.
    ///
    /// # Errors
    /// [`ArtifactTypeError::NotFound`], [`ArtifactTypeError::UnknownPromptSet`],
    /// [`ArtifactTypeError::NotServed`], or storage failures.
    pub async fn artifact_type_default_prompt_set(
        &self,
        artifact_type: &ProfileName,
        prompt_group: &ProfileName,
    ) -> Result<(), ArtifactTypeError> {
        let now = util::now_rfc3339()?;
        let tx = begin_with_lock_retry(self.conn(), TransactionBehavior::Immediate, |_| {
            std::future::ready(())
        })
        .await?;
        if !type_present(&tx, artifact_type).await? {
            return Err(ArtifactTypeError::NotFound {
                name: artifact_type.clone(),
            });
        }
        if !group_present(&tx, prompt_group).await? {
            return Err(ArtifactTypeError::UnknownPromptSet {
                name: prompt_group.clone(),
            });
        }
        let mut rows = tx
            .query(
                "SELECT 1 FROM prompt_group_types WHERE prompt_group = ?1 AND artifact_type = ?2",
                [
                    Value::Text(prompt_group.as_str().to_owned()),
                    Value::Text(artifact_type.as_str().to_owned()),
                ],
            )
            .await
            .seal()?;
        let served = rows.next().await.seal()?.is_some();
        drop(rows);
        if !served {
            return Err(ArtifactTypeError::NotServed {
                prompt_group: prompt_group.clone(),
                artifact_type: artifact_type.clone(),
            });
        }
        tx.execute(
            "INSERT INTO artifact_type_default_prompt (artifact_type, prompt_group, updated_at)
             VALUES (?1, ?2, ?3)
             ON CONFLICT(artifact_type) DO UPDATE SET
                prompt_group = excluded.prompt_group, updated_at = excluded.updated_at",
            [
                Value::Text(artifact_type.as_str().to_owned()),
                Value::Text(prompt_group.as_str().to_owned()),
                Value::Text(now),
            ],
        )
        .await
        .seal()?;
        commit(tx).await?;
        Ok(())
    }

    /// Clears the user's prompt set for `artifact_type`; `Ok(false)` when none
    /// was declared.
    ///
    /// # Errors
    /// Contention past the budget or driver failures.
    pub async fn artifact_type_default_prompt_clear(
        &self,
        artifact_type: &ProfileName,
    ) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(artifact_type.as_str().to_owned())];
        let affected = execute_with_lock_retry(
            || {
                self.conn().execute(
                    "DELETE FROM artifact_type_default_prompt WHERE artifact_type = ?1",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Seeds the shipped artifact types and the shipped prompt set's served
    /// types, each ONCE PER KEY: a deleted or edited row stays as the user left
    /// it. Returns the count of rows written.
    ///
    /// # Errors
    /// A malformed shipped seed ([`SettingsError::CorruptRow`]), or storage
    /// failures.
    pub async fn seed_default_artifact_types(&self) -> Result<usize, SettingsError> {
        let (types, served) = shipped_artifact_types()?;
        let now = util::now_rfc3339()?;
        let type_rows = types
            .iter()
            .map(|t| {
                Ok(SeedRow {
                    key: t.name.as_str().to_owned(),
                    params: vec![
                        Value::Text(t.name.as_str().to_owned()),
                        Value::Text(t.description.as_str().to_owned()),
                        Value::Text(serde_json::to_string(&t.covers)?),
                        Value::Text(now.clone()),
                    ],
                })
            })
            .collect::<Result<Vec<_>, SettingsError>>()?;
        let served_rows = served
            .iter()
            .map(|(group, t)| SeedRow {
                key: format!("{}/{}", group.as_str(), t.as_str()),
                params: vec![
                    Value::Text(group.as_str().to_owned()),
                    Value::Text(t.as_str().to_owned()),
                ],
            })
            .collect();
        let tx = crate::migrate::begin_migration_tx(self.conn()).await?;
        let mut written = seed_rows(
            &tx,
            "artifact_types",
            "INSERT INTO artifact_types (name, description, covers, created_at, updated_at)
             VALUES (?1, ?2, ?3, ?4, ?4) ON CONFLICT(name) DO NOTHING",
            type_rows,
            &now,
        )
        .await?;
        // A served row whose type the user deleted cannot land; it is skipped
        // by the WHERE and still recorded, so the deletion holds.
        written += seed_rows(
            &tx,
            "prompt_group_types",
            "INSERT INTO prompt_group_types (prompt_group, artifact_type)
             SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM artifact_types WHERE name = ?2)
             ON CONFLICT DO NOTHING",
            served_rows,
            &now,
        )
        .await?;
        crate::migrate::commit_migration_tx(tx).await?;
        Ok(written)
    }
}

/// One shipped type.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArtifactTypeSeed {
    /// The type's name.
    pub name: ProfileName,
    /// What it is for.
    pub description: Description,
    /// Language and format names it covers.
    pub covers: Vec<String>,
}

#[derive(serde::Deserialize)]
struct SeedFile {
    types: Vec<SeedType>,
    served: Vec<SeedServed>,
}

#[derive(serde::Deserialize)]
struct SeedType {
    name: String,
    description: String,
    covers: Vec<String>,
}

#[derive(serde::Deserialize)]
struct SeedServed {
    prompt_group: String,
    types: Vec<String>,
}

/// A `(prompt set, artifact type)` pair a shipped prompt set serves.
pub type ServedType = (ProfileName, ProfileName);

/// The shipped artifact types and the pairs shipped prompt sets serve,
/// checked.
///
/// # Errors
/// [`SettingsError::CorruptRow`] for a malformed seed: a build defect.
pub fn shipped_artifact_types() -> Result<(Vec<ArtifactTypeSeed>, Vec<ServedType>), SettingsError> {
    let bad = |what: String| SettingsError::CorruptRow(format!("shipped artifact types: {what}"));
    let file: SeedFile = serde_json::from_str(SEED_ARTIFACT_TYPES)?;
    let mut types = Vec::new();
    for t in file.types {
        let name = ProfileName::parse(&t.name).map_err(|e| bad(e.to_string()))?;
        let covers = checked_covers(&name, &t.covers).map_err(|e| bad(e.to_string()))?;
        types.push(ArtifactTypeSeed {
            description: Description::parse(&t.description).map_err(|e| bad(e.to_string()))?,
            name,
            covers,
        });
    }
    let mut served = Vec::new();
    for s in file.served {
        let group = ProfileName::parse(&s.prompt_group).map_err(|e| bad(e.to_string()))?;
        for t in s.types {
            let t = ProfileName::parse(&t).map_err(|e| bad(e.to_string()))?;
            if !types.iter().any(|seed| seed.name == t) {
                return Err(bad(format!(
                    "{} serves unshipped type {}",
                    group.as_str(),
                    t.as_str()
                )));
            }
            served.push((group.clone(), t));
        }
    }
    Ok((types, served))
}

fn row_to_type(row: &Row) -> Result<ArtifactType, SettingsError> {
    let uuid: String = row.get(0).seal()?;
    let name: String = row.get(1).seal()?;
    let corrupt =
        |what: &str| SettingsError::CorruptRow(format!("artifact_types row {name:?}: {what}"));
    let description: String = row.get(2).seal()?;
    let covers: String = row.get(3).seal()?;
    let created_at: String = row.get(4).seal()?;
    let updated_at: String = row.get(5).seal()?;
    Ok(ArtifactType {
        uuid,
        name: ProfileName::parse(&name).map_err(|_| corrupt("unusable name"))?,
        description: Description::parse(&description).map_err(|_| corrupt("blank description"))?,
        covers: serde_json::from_str(&covers).map_err(|_| corrupt("covers is not a name list"))?,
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

    async fn seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.group_create(&name("default")).await.expect("group");
        db.seed_default_artifact_types().await.expect("seed");
        db
    }

    fn names(listing: &Listing<ArtifactType>) -> Vec<&str> {
        listing.items.iter().map(|t| t.name.as_str()).collect()
    }

    #[tokio::test]
    async fn seeds_types_once_per_name_and_a_deletion_holds() {
        let db = seeded().await;
        let listed = db.artifact_type_list(None).await.expect("list");
        assert_eq!(names(&listed), ["code", "docs", "ebook", "paper"]);
        assert_eq!(
            db.prompt_group_types(&name("default"))
                .await
                .expect("served"),
            [name("code"), name("docs"), name("ebook"), name("paper")]
        );

        db.prompt_group_types_set(
            &name("default"),
            &[name("code"), name("docs"), name("paper")],
        )
        .await
        .expect("stop serving ebook");
        assert!(
            db.artifact_type_delete(&name("ebook"))
                .await
                .expect("delete")
        );
        assert_eq!(db.seed_default_artifact_types().await.expect("re-seed"), 0);
        let listed = db.artifact_type_list(None).await.expect("list");
        assert_eq!(
            names(&listed),
            ["code", "docs", "paper"],
            "a deleted type came back"
        );
        assert!(
            !db.prompt_group_types(&name("default"))
                .await
                .expect("served")
                .contains(&name("ebook"))
        );
    }

    #[tokio::test]
    async fn deleting_a_served_type_refuses() {
        let db = seeded().await;
        match db.artifact_type_delete(&name("paper")).await {
            Err(ArtifactTypeError::ServedBy { prompt_groups, .. }) => {
                assert_eq!(prompt_groups, [name("default")]);
            }
            other => panic!("a served type must refuse, got {other:?}"),
        }
        assert!(db.artifact_type_get(&name("paper")).await.is_ok());
    }

    #[tokio::test]
    async fn the_per_type_default_round_trips_and_must_be_served() {
        let db = seeded().await;
        db.group_create(&name("books")).await.expect("group");
        db.prompt_group_types_set(&name("books"), &[name("ebook")])
            .await
            .expect("serve ebook");
        assert_eq!(
            db.artifact_type_default_prompt(&name("ebook"))
                .await
                .unwrap(),
            None
        );
        db.artifact_type_default_prompt_set(&name("ebook"), &name("books"))
            .await
            .expect("set");
        assert_eq!(
            db.artifact_type_default_prompt(&name("ebook"))
                .await
                .unwrap(),
            Some(name("books"))
        );
        assert!(matches!(
            db.artifact_type_default_prompt_set(&name("code"), &name("books"))
                .await,
            Err(ArtifactTypeError::NotServed { .. })
        ));
        db.prompt_group_types_set(&name("books"), &[])
            .await
            .expect("serve nothing");
        assert_eq!(
            db.artifact_type_default_prompt(&name("ebook"))
                .await
                .unwrap(),
            None,
            "a default the set no longer serves must not survive"
        );
    }

    #[tokio::test]
    async fn a_type_round_trips_and_bad_covers_refuse() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let made = db
            .artifact_type_create(
                &name("notebooks"),
                &describe("Jupyter work."),
                &["python".into(), "markdown".into(), "python".into()],
            )
            .await
            .expect("create");
        assert_eq!(made.covers, ["markdown", "python"]);
        let updated = db
            .artifact_type_update(
                &name("notebooks"),
                &describe("Notes."),
                &["markdown".into()],
            )
            .await
            .expect("update");
        assert_eq!(updated.uuid, made.uuid);
        assert!(matches!(
            db.artifact_type_create(&name("x"), &describe("x"), &[])
                .await,
            Err(ArtifactTypeError::NoCovers { .. })
        ));
        assert!(matches!(
            db.artifact_type_create(&name("x"), &describe("x"), &["Py thon".into()])
                .await,
            Err(ArtifactTypeError::BadCover { .. })
        ));
        assert!(matches!(
            db.artifact_type_create(&name("notebooks"), &describe("x"), &["md".into()])
                .await,
            Err(ArtifactTypeError::AlreadyExists { .. })
        ));
    }

    #[tokio::test]
    async fn deleting_a_prompt_set_clears_what_it_served() {
        let db = seeded().await;
        db.group_create(&name("books")).await.expect("group");
        db.prompt_group_types_set(&name("books"), &[name("ebook")])
            .await
            .expect("serve");
        db.artifact_type_default_prompt_set(&name("ebook"), &name("books"))
            .await
            .expect("default");
        assert!(db.group_delete(&name("books")).await.expect("delete"));
        assert_eq!(
            db.artifact_type_default_prompt(&name("ebook"))
                .await
                .unwrap(),
            None
        );
        db.group_create(&name("books")).await.expect("again");
        assert!(
            db.prompt_group_types(&name("books"))
                .await
                .unwrap()
                .is_empty()
        );
    }
}
