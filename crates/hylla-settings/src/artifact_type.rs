//! The artifact-type registry: what an ingest says its
//! artifact IS, which kinds that covers, which prompt sets serve it, and the
//! prompt set a user declared for it.
//!
//! An OPEN registry: shipped types are seeded once per name as editable rows,
//! and a user declares their own. Nothing here is read as a default by an
//! ingest; the per-type prompt set is read only by a surface that shows it,
//! pre-filled and visible.
//!
//! A type also declares its break points: the splitter and the
//! size its content is cut at. Every write path requires them; a row without
//! them is one an older release wrote, and it reads back as `split: None` so
//! an ingest can refuse it by name rather than guess.

use std::collections::BTreeSet;
use std::num::NonZeroUsize;

use hylla_model::{Splitter, TypeSplit};
use thiserror::Error;
use time::OffsetDateTime;

use crate::db::{Query, Row, Transaction, TransactionBehavior, Value};
use crate::migrate::{begin_migration_tx, commit_migration_tx};
use crate::retry::{
    begin_with_lock_retry, commit_with_lock_retry as commit, count_returned_with_lock_retry,
};
use crate::seed::{
    Conffile, SeedRow, ShippedDifference, canonical_hash, conffile_verdict, record_shipped,
    seed_read_first, seed_rows, shipped_row_id, unreadable,
};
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
    /// The splitter and size the type declares; `None` only on a row an
    /// earlier release wrote and nobody has declared them on since.
    pub split: Option<TypeSplit>,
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
    /// The declared split size is larger than the store can hold.
    #[error("Artifact type \"{name}\": a split size of {max_chars} chars is too large to store.")]
    SplitTooLarge {
        /// The type being written.
        name: ProfileName,
        /// The declared size.
        max_chars: NonZeroUsize,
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

const TYPE_COLUMNS: &str =
    "uuid, name, description, covers, created_at, updated_at, splitter, split_max_chars";

/// The two split columns as bound parameters, refusing a size the column
/// cannot hold rather than clamping it.
fn split_params(name: &ProfileName, split: &TypeSplit) -> Result<[Value; 2], ArtifactTypeError> {
    let chars =
        i64::try_from(split.max_chars.get()).map_err(|_| ArtifactTypeError::SplitTooLarge {
            name: name.clone(),
            max_chars: split.max_chars,
        })?;
    Ok([
        Value::Text(split.splitter.name().to_owned()),
        Value::Integer(chars),
    ])
}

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

fn exists(tx: &Transaction, sql: &str, key: &str) -> Result<bool, SettingsError> {
    let mut rows = tx.query(sql, [Value::Text(key.to_owned())]).seal()?;
    Ok(rows.next().is_some())
}

fn type_present(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    exists(
        tx,
        "SELECT 1 FROM artifact_types WHERE name = ?1",
        name.as_str(),
    )
}

fn group_present(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    exists(
        tx,
        "SELECT 1 FROM prompt_groups WHERE name = ?1",
        name.as_str(),
    )
}

fn parse_name(table: &str, raw: &str) -> Result<ProfileName, SettingsError> {
    ProfileName::parse(raw)
        .map_err(|_| SettingsError::CorruptRow(format!("{table} row {raw:?}: unusable name")))
}

impl SettingsDb {
    /// Stores a new artifact type with its declared break points.
    ///
    /// # Errors
    /// [`ArtifactTypeError::AlreadyExists`], [`ArtifactTypeError::NoCovers`],
    /// [`ArtifactTypeError::BadCover`], [`ArtifactTypeError::SplitTooLarge`],
    /// or storage failures.
    pub async fn artifact_type_create(
        &self,
        name: &ProfileName,
        description: &Description,
        covers: &[String],
        split: TypeSplit,
    ) -> Result<ArtifactType, ArtifactTypeError> {
        let covers = checked_covers(name, covers)?;
        let [splitter, max_chars] = split_params(name, &split)?;
        let now = util::now_rfc3339()?;
        let covers = serde_json::to_string(&covers).map_err(SettingsError::from)?;
        let (created, description) = (name.clone(), description.as_str().to_owned());
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if type_present(&tx, &created)? {
                    return Err(ArtifactTypeError::AlreadyExists { name: created });
                }
                tx.execute(
                    "INSERT INTO artifact_types
                        (name, description, covers, created_at, updated_at, splitter,
                         split_max_chars)
                     VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6)",
                    [
                        Value::Text(created.as_str().to_owned()),
                        Value::Text(description),
                        Value::Text(covers),
                        Value::Text(now),
                        splitter,
                        max_chars,
                    ],
                )
                .seal()?;
                Ok(commit(tx)?)
            })
            .await?;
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
        match rows.next() {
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

    /// Replaces a type's description, covers and break points, keeping its
    /// uuid and `created_at`.
    ///
    /// # Errors
    /// [`ArtifactTypeError::NotFound`], [`ArtifactTypeError::NoCovers`],
    /// [`ArtifactTypeError::BadCover`], [`ArtifactTypeError::SplitTooLarge`],
    /// or storage failures.
    pub async fn artifact_type_update(
        &self,
        name: &ProfileName,
        description: &Description,
        covers: &[String],
        split: TypeSplit,
    ) -> Result<ArtifactType, ArtifactTypeError> {
        let covers = checked_covers(name, covers)?;
        let [splitter, max_chars] = split_params(name, &split)?;
        let now = util::now_rfc3339()?;
        let covers = serde_json::to_string(&covers).map_err(SettingsError::from)?;
        let (updated, description) = (name.clone(), description.as_str().to_owned());
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if !type_present(&tx, &updated)? {
                    return Err(ArtifactTypeError::NotFound { name: updated });
                }
                tx.execute(
                    "UPDATE artifact_types SET description = ?2, covers = ?3, updated_at = ?4,
                        splitter = ?5, split_max_chars = ?6
                     WHERE name = ?1",
                    [
                        Value::Text(updated.as_str().to_owned()),
                        Value::Text(description),
                        Value::Text(covers),
                        Value::Text(now),
                        splitter,
                        max_chars,
                    ],
                )
                .seal()?;
                Ok(commit(tx)?)
            })
            .await?;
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
        let name = name.clone();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if !type_present(&tx, &name)? {
                    return Ok(false);
                }
                let rows = tx
                    .query(
                        "SELECT prompt_group FROM prompt_group_types WHERE artifact_type = ?1
                         ORDER BY prompt_group",
                        [Value::Text(name.as_str().to_owned())],
                    )
                    .seal()?;
                let mut serving = Vec::new();
                for row in rows {
                    let raw: String = row.get(0).seal()?;
                    serving.push(parse_name("prompt_group_types", &raw)?);
                }
                if !serving.is_empty() {
                    return Err(ArtifactTypeError::ServedBy {
                        name,
                        prompt_groups: serving,
                    });
                }
                tx.execute(
                    "DELETE FROM artifact_types WHERE name = ?1",
                    [Value::Text(name.as_str().to_owned())],
                )
                .seal()?;
                commit(tx)?;
                Ok(true)
            })
            .await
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
        let rows = self
            .conn()
            .query(
                "SELECT artifact_type FROM prompt_group_types WHERE prompt_group = ?1
                 ORDER BY artifact_type",
                [Value::Text(prompt_group.as_str().to_owned())],
            )
            .await
            .seal()?;
        let mut out = Vec::new();
        for row in rows {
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
        let (set, wanted) = (
            prompt_group.clone(),
            types.iter().cloned().collect::<BTreeSet<ProfileName>>(),
        );
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if !group_present(&tx, &set)? {
                    return Err(ArtifactTypeError::UnknownPromptSet { name: set });
                }
                let mut missing = Vec::new();
                for t in &wanted {
                    if !type_present(&tx, t)? {
                        missing.push(t.clone());
                    }
                }
                if !missing.is_empty() {
                    return Err(ArtifactTypeError::UnknownTypes { names: missing });
                }
                let group = || Value::Text(set.as_str().to_owned());
                tx.execute(
                    "DELETE FROM prompt_group_types WHERE prompt_group = ?1",
                    [group()],
                )
                .seal()?;
                for t in &wanted {
                    tx.execute(
                        "INSERT INTO prompt_group_types (prompt_group, artifact_type)
                         VALUES (?1, ?2)",
                        [group(), Value::Text(t.as_str().to_owned())],
                    )
                    .seal()?;
                }
                tx.execute(
                    "DELETE FROM artifact_type_default_prompt WHERE prompt_group = ?1
                     AND artifact_type NOT IN
                         (SELECT artifact_type FROM prompt_group_types WHERE prompt_group = ?1)",
                    [group()],
                )
                .seal()?;
                Ok(commit(tx)?)
            })
            .await?;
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
        match rows.next() {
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
        let (artifact_type, prompt_group) = (artifact_type.clone(), prompt_group.clone());
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if !type_present(&tx, &artifact_type)? {
                    return Err(ArtifactTypeError::NotFound {
                        name: artifact_type,
                    });
                }
                if !group_present(&tx, &prompt_group)? {
                    return Err(ArtifactTypeError::UnknownPromptSet { name: prompt_group });
                }
                let served = tx
                    .query(
                        "SELECT 1 FROM prompt_group_types
                          WHERE prompt_group = ?1 AND artifact_type = ?2",
                        [
                            Value::Text(prompt_group.as_str().to_owned()),
                            Value::Text(artifact_type.as_str().to_owned()),
                        ],
                    )
                    .seal()?
                    .next()
                    .is_some();
                if !served {
                    return Err(ArtifactTypeError::NotServed {
                        prompt_group,
                        artifact_type,
                    });
                }
                tx.execute(
                    "INSERT INTO artifact_type_default_prompt
                         (artifact_type, prompt_group, updated_at)
                     VALUES (?1, ?2, ?3)
                     ON CONFLICT(artifact_type) DO UPDATE SET
                        prompt_group = excluded.prompt_group, updated_at = excluded.updated_at",
                    [
                        Value::Text(artifact_type.as_str().to_owned()),
                        Value::Text(prompt_group.as_str().to_owned()),
                        Value::Text(now),
                    ],
                )
                .seal()?;
                Ok(commit(tx)?)
            })
            .await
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
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM artifact_type_default_prompt WHERE artifact_type = ?1
                     RETURNING artifact_type",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Seeds the shipped artifact types under the dpkg conffile rule, then the
    /// shipped prompt set's served types once per key. A type never seeded
    /// lands; an unedited one (its seeded body, or one listed as
    /// `previously_shipped`) moves to this release's covers, so a kind a
    /// release adds reaches an existing install; an edited one is kept; a
    /// deleted one stays deleted. Returns the count of rows written.
    ///
    /// # Errors
    /// A malformed shipped seed ([`SettingsError::CorruptRow`]), or storage
    /// failures.
    pub async fn seed_default_artifact_types(&self) -> Result<usize, SettingsError> {
        let (types, served) = shipped_artifact_types()?;
        let now = util::now_rfc3339()?;
        let served_rows = served
            .iter()
            .map(|(group, t)| SeedRow {
                key: format!("{}/{}", group.as_str(), t.as_str()),
                params: vec![
                    Value::Text(group.as_str().to_owned()),
                    Value::Text(t.as_str().to_owned()),
                ],
            })
            .collect::<Vec<_>>();
        seed_read_first(self.conn(), move |s| {
            let mut written = 0;
            for t in &types {
                let shipped = canonical_hash(&seed_body(t))?;
                let current = current_type_hash(s.tx(), &t.name)?;
                let verdict = conffile_verdict(
                    s,
                    ARTIFACT_TYPE_SEED_SET,
                    t.name.as_str(),
                    &shipped,
                    &t.previously_shipped,
                    current.as_deref(),
                    &now,
                )?;
                if matches!(verdict, Conffile::Insert | Conffile::Replace) {
                    s.write()?.run(TYPE_UPSERT, type_params(t, &now)?).seal()?;
                    written += 1;
                }
            }
            // A served row whose type the user deleted cannot land; it is
            // skipped by the WHERE and still recorded, so the deletion holds.
            written += seed_rows(
                s,
                "prompt_group_types",
                "INSERT INTO prompt_group_types (prompt_group, artifact_type)
                 SELECT ?1, ?2 WHERE EXISTS (SELECT 1 FROM artifact_types WHERE name = ?2)
                 ON CONFLICT DO NOTHING",
                &served_rows,
                &now,
            )?;
            Ok(written)
        })
        .await
    }

    /// Every shipped type whose stored row is not this release's body. A type
    /// the user deleted is not listed: deleting it was their choice.
    pub(crate) async fn artifact_types_shipped_differences(
        &self,
    ) -> Result<Vec<ShippedDifference>, SettingsError> {
        let mut out = Vec::new();
        for t in shipped_artifact_types()?.0 {
            let shipped = seed_body(&t);
            let yours = match self.artifact_type_get(&t.name).await {
                Ok(stored) => stored_body(&stored),
                Err(ArtifactTypeError::NotFound { .. }) => continue,
                Err(ArtifactTypeError::Settings(
                    e @ (SettingsError::CorruptRow(_) | SettingsError::Json(_)),
                )) => unreadable(&e),
                Err(ArtifactTypeError::Settings(e)) => return Err(e),
                Err(e) => return Err(SettingsError::CorruptRow(e.to_string())),
            };
            if canonical_hash(&yours)? != canonical_hash(&shipped)? {
                out.push(ShippedDifference::new(
                    ARTIFACT_TYPE_SEED_SET,
                    t.name.as_str(),
                    yours,
                    shipped,
                ));
            }
        }
        Ok(out)
    }

    /// Writes this release's type `name` over the stored row, bringing back one
    /// the user deleted, and records it as shipped so the next release moves it
    /// again.
    ///
    /// # Errors
    /// [`SettingsError::NotShipped`] when no shipped type has this name; seed,
    /// timestamp or driver failures.
    pub(crate) async fn artifact_type_reset_to_shipped(
        &self,
        name: &str,
    ) -> Result<(), SettingsError> {
        let t = shipped_artifact_types()?
            .0
            .into_iter()
            .find(|t| t.name.as_str() == name)
            .ok_or_else(|| SettingsError::NotShipped {
                id: shipped_row_id(ARTIFACT_TYPE_SEED_SET, name),
            })?;
        let hash = canonical_hash(&seed_body(&t))?;
        let now = util::now_rfc3339()?;
        let name = name.to_owned();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_migration_tx(conn)?;
                tx.run(TYPE_UPSERT, type_params(&t, &now)?).seal()?;
                record_shipped(&tx, ARTIFACT_TYPE_SEED_SET, &name, &hash, &now)?;
                commit_migration_tx(tx)
            })
            .await
    }
}

/// The `shipped_seed_rows` set the shipped types are recorded under.
pub(crate) const ARTIFACT_TYPE_SEED_SET: &str = "artifact_types";

/// Writes a whole shipped type, keeping an existing row's uuid and
/// `created_at`.
const TYPE_UPSERT: &str = "INSERT INTO artifact_types
        (name, description, covers, created_at, updated_at, splitter, split_max_chars)
     VALUES (?1, ?2, ?3, ?4, ?4, ?5, ?6)
     ON CONFLICT(name) DO UPDATE SET
        description = excluded.description, covers = excluded.covers,
        updated_at = excluded.updated_at, splitter = excluded.splitter,
        split_max_chars = excluded.split_max_chars";

fn type_params(t: &ArtifactTypeSeed, now: &str) -> Result<Vec<Value>, SettingsError> {
    let [splitter, max_chars] =
        split_params(&t.name, &t.split).map_err(|e| SettingsError::CorruptRow(e.to_string()))?;
    Ok(vec![
        Value::Text(t.name.as_str().to_owned()),
        Value::Text(t.description.as_str().to_owned()),
        Value::Text(serde_json::to_string(&t.covers)?),
        Value::Text(now.to_owned()),
        splitter,
        max_chars,
    ])
}

/// The body the conffile hash covers: everything but the key and the
/// timestamps. Covers are sorted and deduplicated on every write path, so one
/// set of covers has one body.
///
/// A row with no declared split hashes exactly as the releases before split
/// declarations did, so an unedited row those releases seeded is still known
/// unedited and takes this release's body.
fn type_body(
    description: &Description,
    covers: &[String],
    split: Option<&TypeSplit>,
) -> serde_json::Value {
    let mut body = serde_json::json!({ "description": description.as_str(), "covers": covers });
    if let Some(split) = split {
        body["splitter"] = serde_json::json!(split.splitter.name());
        body["split_max_chars"] = serde_json::json!(split.max_chars.get());
    }
    body
}

fn seed_body(t: &ArtifactTypeSeed) -> serde_json::Value {
    type_body(&t.description, &t.covers, Some(&t.split))
}

fn stored_body(t: &ArtifactType) -> serde_json::Value {
    type_body(&t.description, &t.covers, t.split.as_ref())
}

/// The conffile hash of the stored type `name`, if a row exists. A row that
/// does not read hashes as no shipped body can, so it is kept as an edit.
fn current_type_hash(
    tx: &Transaction,
    name: &ProfileName,
) -> Result<Option<String>, SettingsError> {
    let mut rows = tx
        .query(
            &format!("SELECT {TYPE_COLUMNS} FROM artifact_types WHERE name = ?1"),
            [Value::Text(name.as_str().to_owned())],
        )
        .seal()?;
    let Some(row) = rows.next() else {
        return Ok(None);
    };
    match row_to_type(&row) {
        Ok(stored) => Ok(Some(canonical_hash(&stored_body(&stored))?)),
        Err(SettingsError::CorruptRow(_) | SettingsError::Json(_)) => {
            Ok(Some("unreadable".to_owned()))
        }
        Err(e) => Err(e),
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
    /// The splitter and size it declares.
    pub split: TypeSplit,
    /// Conffile hashes of the bodies earlier releases wrote, so a row still
    /// holding one is known unedited although no hash was recorded for it.
    pub previously_shipped: Vec<String>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedFile {
    types: Vec<SeedType>,
    served: Vec<SeedServed>,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedType {
    name: String,
    description: String,
    covers: Vec<String>,
    splitter: String,
    split_max_chars: NonZeroUsize,
    #[serde(default)]
    previously_shipped: Vec<SeedTypeBody>,
}

/// One earlier shipped body of a type, from before types declared a split.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct SeedTypeBody {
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
        let previously_shipped = t
            .previously_shipped
            .iter()
            .map(|body| {
                let description =
                    Description::parse(&body.description).map_err(|e| bad(e.to_string()))?;
                let covers = checked_covers(&name, &body.covers).map_err(|e| bad(e.to_string()))?;
                canonical_hash(&type_body(&description, &covers, None))
            })
            .collect::<Result<Vec<_>, SettingsError>>()?;
        let split = TypeSplit {
            splitter: Splitter::parse(&t.splitter).map_err(|e| bad(e.to_string()))?,
            max_chars: t.split_max_chars,
        };
        types.push(ArtifactTypeSeed {
            description: Description::parse(&t.description).map_err(|e| bad(e.to_string()))?,
            name,
            covers,
            split,
            previously_shipped,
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
    let splitter: Option<String> = row.get(6).seal()?;
    let max_chars: Option<i64> = row.get(7).seal()?;
    // Both or neither: every write path sets the pair, so one without the
    // other is a hand edit, and reading it as "no split" would hide it.
    let split = match (splitter, max_chars) {
        (None, None) => None,
        (Some(splitter), Some(max_chars)) => Some(TypeSplit {
            splitter: Splitter::parse(&splitter).map_err(|e| corrupt(&e.to_string()))?,
            max_chars: usize::try_from(max_chars)
                .ok()
                .and_then(NonZeroUsize::new)
                .ok_or_else(|| corrupt("split_max_chars is not a positive size"))?,
        }),
        _ => return Err(corrupt("splitter and split_max_chars must be set together")),
    };
    Ok(ArtifactType {
        uuid,
        name: ProfileName::parse(&name).map_err(|_| corrupt("unusable name"))?,
        description: Description::parse(&description).map_err(|_| corrupt("blank description"))?,
        covers: serde_json::from_str(&covers).map_err(|_| corrupt("covers is not a name list"))?,
        split,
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

    fn split(splitter: Splitter, chars: usize) -> TypeSplit {
        TypeSplit {
            splitter,
            max_chars: NonZeroUsize::new(chars).expect("positive"),
        }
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

    /// The covers the first release wrote for `code`, before any hash was
    /// recorded.
    const FIRST_CODE_COVERS: &[&str] = &[
        "go",
        "typescript",
        "tsx",
        "javascript",
        "python",
        "rust",
        "java",
        "c",
        "cpp",
        "csharp",
        "ruby",
        "json",
        "html",
        "css",
        "yaml",
        "toml",
        "xml",
        "makefile",
        "bash",
        "markdown",
        "dockerfile",
        "github-actions",
        "lockfile",
    ];

    /// Puts `code` back as the first release left it: its covers, and a seed
    /// record with no hash.
    async fn as_the_first_release_seeded_it(db: &SettingsDb, covers: &[&str]) {
        let covers: Vec<String> = covers.iter().map(|c| (*c).to_owned()).collect();
        let covers = checked_covers(&name("code"), &covers).expect("covers");
        db.conn()
            .execute(
                "UPDATE artifact_types SET covers = ?1, splitter = NULL, split_max_chars = NULL
                 WHERE name = 'code'",
                [Value::Text(serde_json::to_string(&covers).expect("json"))],
            )
            .await
            .expect("old covers");
        db.conn()
            .execute(
                "UPDATE shipped_seed_rows SET seeded_hash = NULL
                 WHERE seed_set = 'artifact_types' AND seed_key = 'code'",
                (),
            )
            .await
            .expect("no recorded hash");
    }

    /// An install seeded before `code` covered `dotenv` and `jsonl` gets them
    /// on the next seed, keeping the row's identity; the other shipped types
    /// are already current and are not rewritten.
    #[tokio::test]
    async fn an_unedited_code_type_takes_the_covers_a_release_adds() {
        let db = seeded().await;
        let before = db.artifact_type_get(&name("code")).await.expect("code");
        as_the_first_release_seeded_it(&db, FIRST_CODE_COVERS).await;

        assert_eq!(db.seed_default_artifact_types().await.expect("re-seed"), 1);
        let after = db.artifact_type_get(&name("code")).await.expect("code");
        for kind in ["dotenv", "jsonl"] {
            assert!(after.covers.iter().any(|c| c == kind), "{kind}");
        }
        assert_eq!(after.covers, before.covers);
        assert_eq!(after.uuid, before.uuid);
        assert_eq!(after.created_at, before.created_at);
        assert_eq!(db.shipped_differences().await.expect("review"), []);
        assert_eq!(db.seed_default_artifact_types().await.expect("again"), 0);
    }

    /// The covers `code` shipped with before the light grammars.
    const LAST_CODE_COVERS: &[&str] = &[
        "go",
        "typescript",
        "tsx",
        "javascript",
        "python",
        "rust",
        "json",
        "html",
        "css",
        "yaml",
        "toml",
        "xml",
        "makefile",
        "bash",
        "markdown",
        "dockerfile",
        "github-actions",
        "lockfile",
        "dotenv",
        "jsonl",
    ];

    /// The light grammars this release adds to `code`.
    const LIGHT_KINDS: [&str; 13] = [
        "ruby",
        "sql",
        "ini",
        "requirements",
        "zsh",
        "powershell",
        "gomod",
        "proto",
        "rst",
        "just",
        "svelte",
        "vue",
        "astro",
    ];

    /// An unedited `code` type left by the release before the light grammars
    /// takes them on the next seed, with no action of the user's: one whose
    /// seed record holds that release's body, and one whose record holds no
    /// hash and whose row has no split, as the oldest installs have.
    #[tokio::test]
    async fn an_unedited_code_type_takes_the_light_grammars() {
        for recorded in [true, false] {
            let db = seeded().await;
            let before = db.artifact_type_get(&name("code")).await.expect("code");
            let last: Vec<String> = LAST_CODE_COVERS.iter().map(|c| (*c).to_owned()).collect();
            let last = checked_covers(&name("code"), &last).expect("covers");
            let covers = Value::Text(serde_json::to_string(&last).expect("json"));
            let seeded_hash = if recorded {
                let split = before.split.expect("seeded split");
                db.conn()
                    .execute(
                        "UPDATE artifact_types SET covers = ?1 WHERE name = 'code'",
                        [covers],
                    )
                    .await
                    .expect("the last covers");
                Value::Text(
                    canonical_hash(&type_body(&before.description, &last, Some(&split)))
                        .expect("hash"),
                )
            } else {
                db.conn()
                    .execute(
                        "UPDATE artifact_types SET covers = ?1, splitter = NULL,
                         split_max_chars = NULL WHERE name = 'code'",
                        [covers],
                    )
                    .await
                    .expect("the last covers, no split");
                Value::Null
            };
            db.conn()
                .execute(
                    "UPDATE shipped_seed_rows SET seeded_hash = ?1
                     WHERE seed_set = 'artifact_types' AND seed_key = 'code'",
                    [seeded_hash],
                )
                .await
                .expect("the seed record");

            assert_eq!(
                db.seed_default_artifact_types().await.expect("re-seed"),
                1,
                "recorded={recorded}"
            );
            let after = db.artifact_type_get(&name("code")).await.expect("code");
            for kind in LIGHT_KINDS {
                assert!(
                    after.covers.iter().any(|c| c == kind),
                    "{kind}, recorded={recorded}"
                );
            }
            assert_eq!(after.covers, before.covers);
            assert_eq!(after.uuid, before.uuid);
            assert_eq!(db.shipped_differences().await.expect("review"), []);
        }
    }

    /// A `code` type the user edited is kept, listed for review, and a reset
    /// takes the shipped covers.
    #[tokio::test]
    async fn an_edited_code_type_is_kept_and_listed_for_review() {
        let db = seeded().await;
        let code = db.artifact_type_get(&name("code")).await.expect("code");
        let mut edited: Vec<String> = FIRST_CODE_COVERS.iter().map(|c| (*c).to_owned()).collect();
        edited.push("zig".to_owned());
        db.artifact_type_update(
            &name("code"),
            &code.description,
            &edited,
            code.split.expect("seeded split"),
        )
        .await
        .expect("edit");

        assert_eq!(db.seed_default_artifact_types().await.expect("re-seed"), 0);
        let kept = db.artifact_type_get(&name("code")).await.expect("code");
        assert!(kept.covers.iter().any(|c| c == "zig"), "the edit is kept");
        assert!(!kept.covers.iter().any(|c| c == "jsonl"));
        let review = db.shipped_differences().await.expect("review");
        let [diff] = review.as_slice() else {
            panic!("one difference: {review:?}");
        };
        assert_eq!(diff.id, "artifact_types/code");

        db.reset_to_shipped("artifact_types/code")
            .await
            .expect("reset");
        assert_eq!(
            db.artifact_type_get(&name("code"))
                .await
                .expect("code")
                .covers,
            code.covers
        );
        assert_eq!(db.shipped_differences().await.expect("review"), []);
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
                split(Splitter::Paragraphs, 1200),
            )
            .await
            .expect("create");
        assert_eq!(made.covers, ["markdown", "python"]);
        assert_eq!(made.split, Some(split(Splitter::Paragraphs, 1200)));
        let updated = db
            .artifact_type_update(
                &name("notebooks"),
                &describe("Notes."),
                &["markdown".into()],
                split(Splitter::Lines, 800),
            )
            .await
            .expect("update");
        assert_eq!(updated.uuid, made.uuid);
        assert_eq!(updated.split, Some(split(Splitter::Lines, 800)));
        let any = split(Splitter::Lines, 10);
        assert!(matches!(
            db.artifact_type_create(&name("x"), &describe("x"), &[], any)
                .await,
            Err(ArtifactTypeError::NoCovers { .. })
        ));
        assert!(matches!(
            db.artifact_type_create(&name("x"), &describe("x"), &["Py thon".into()], any)
                .await,
            Err(ArtifactTypeError::BadCover { .. })
        ));
        assert!(matches!(
            db.artifact_type_create(&name("notebooks"), &describe("x"), &["md".into()], any)
                .await,
            Err(ArtifactTypeError::AlreadyExists { .. })
        ));
    }

    /// Every shipped type declares its break points.
    #[tokio::test]
    async fn every_shipped_type_declares_a_splitter_and_size() {
        let db = seeded().await;
        for t in db.artifact_type_list(None).await.expect("list").items {
            assert_eq!(
                t.split,
                Some(split(Splitter::Lines, 4000)),
                "{} declares no split",
                t.name
            );
        }
    }

    /// A size the column cannot hold is refused, never clamped.
    #[tokio::test]
    async fn a_split_size_too_large_to_store_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let huge = TypeSplit {
            splitter: Splitter::Lines,
            max_chars: NonZeroUsize::MAX,
        };
        assert!(matches!(
            db.artifact_type_create(&name("x"), &describe("x"), &["md".into()], huge)
                .await,
            Err(ArtifactTypeError::SplitTooLarge { .. })
        ));
        assert!(matches!(
            db.artifact_type_get(&name("x")).await,
            Err(ArtifactTypeError::NotFound { .. })
        ));
    }

    /// Puts `name` back as a release before split declarations left it: no
    /// split, and the seed record holding that body's hash.
    async fn as_a_release_before_splits_seeded_it(db: &SettingsDb, name: &str) {
        let t = db
            .artifact_type_get(&ProfileName::parse(name).expect("name"))
            .await
            .expect("type");
        db.conn()
            .execute(
                "UPDATE artifact_types SET splitter = NULL, split_max_chars = NULL
                 WHERE name = ?1",
                [Value::Text(name.to_owned())],
            )
            .await
            .expect("drop the split");
        let old = canonical_hash(&type_body(&t.description, &t.covers, None)).expect("hash");
        db.conn()
            .execute(
                "UPDATE shipped_seed_rows SET seeded_hash = ?1
                 WHERE seed_set = 'artifact_types' AND seed_key = ?2",
                [Value::Text(old), Value::Text(name.to_owned())],
            )
            .await
            .expect("record the old body");
    }

    /// An install whose shipped types predate split declarations: an unedited
    /// one takes this release's split on the next seed; one the user edited
    /// is kept with no split, reads back as `None`, and is listed for review.
    #[tokio::test]
    async fn an_unedited_type_takes_the_split_and_an_edited_one_is_kept_without() {
        let db = seeded().await;
        as_a_release_before_splits_seeded_it(&db, "paper").await;
        as_a_release_before_splits_seeded_it(&db, "docs").await;
        db.conn()
            .execute(
                "UPDATE artifact_types SET covers = '[\"markdown\",\"org\"]' WHERE name = 'docs'",
                (),
            )
            .await
            .expect("the user's edit");

        assert_eq!(db.seed_default_artifact_types().await.expect("re-seed"), 1);
        let paper = db.artifact_type_get(&name("paper")).await.expect("paper");
        assert_eq!(paper.split, Some(split(Splitter::Lines, 4000)));
        let docs = db.artifact_type_get(&name("docs")).await.expect("docs");
        assert_eq!(docs.split, None, "an edited type is never rewritten");
        let review = db.shipped_differences().await.expect("review");
        assert_eq!(
            review.iter().map(|d| d.id.as_str()).collect::<Vec<_>>(),
            ["artifact_types/docs"]
        );
    }

    /// A row with one split column and not the other, or an unknown splitter,
    /// is a hand edit: it reads as corrupt, never as "no split".
    #[tokio::test]
    async fn a_half_declared_or_unknown_split_reads_as_corrupt() {
        let db = seeded().await;
        for sql in [
            "UPDATE artifact_types SET split_max_chars = NULL WHERE name = 'paper'",
            "UPDATE artifact_types SET splitter = 'sentences', split_max_chars = 10
             WHERE name = 'paper'",
        ] {
            db.conn().execute(sql, ()).await.expect("hand edit");
            assert!(
                matches!(
                    db.artifact_type_get(&name("paper")).await,
                    Err(ArtifactTypeError::Settings(SettingsError::CorruptRow(_)))
                ),
                "{sql}"
            );
        }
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
        db.group_create(&name("books"))
            .await
            .expect("a deleted name is free again");
        assert!(
            db.prompt_group_types(&name("books"))
                .await
                .unwrap()
                .is_empty()
        );
    }
}
