//! The `prompt_groups` repo: the registry of the group names the template and
//! granularity keys are filed under.
//!
//! A group EXISTS because it was created, not because some row happens to
//! reference it. Without this table the only way to ask "does this group exist?"
//! is to look for a row keyed on it, and that read cannot tell an UNKNOWN group
//! from a KNOWN EMPTY one — the two states an editing surface must distinguish
//! before it offers to write a body. So the existence read here touches
//! `prompt_groups` and NOTHING else.
//!
//! The name is whatever the user declared. There is no compiled vocabulary and
//! no enumeration anywhere on this path: the only constraint is
//! [`ProfileName::parse`], which refuses a key nobody could see or retype, and
//! Hylla never decides WHICH groups may exist (HYLLA.md §1).
//!
//! A group is a prompt COMPONENT (DL-378 item 2) and carries a description.
//!
//! Deleting a group a saved profile names, or templates still reference, is
//! REFUSED, naming them. Cascading
//! would destroy declared bodies and orphaning would leave rows keyed on a group
//! no read resolves; the refusal is the only option that loses nothing.

use thiserror::Error;
use time::OffsetDateTime;

use crate::db::{Query, Row, TransactionBehavior, Value};
use crate::prompt_profile::{profiles_naming, stored_description};
use crate::prompt_seed::shipped_layer_on;
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry, count_returned_with_lock_retry};
use crate::util::{self, Listing, list_drained};
use crate::{ComponentSeed, Description, ProfileName, SealDriverError, SettingsDb, SettingsError};

/// Why a prompt-group registry call failed.
///
/// A dedicated type rather than a bare [`SettingsError`]: a caller deciding
/// whether to create, to warn, or to retire referencing rows must branch on
/// these three outcomes without matching a variant shared with every other repo.
#[derive(Debug, Error)]
pub enum PromptGroupError {
    /// No group of this name is registered. The name is carried so a surface can
    /// echo the key it actually looked up rather than the one it meant to.
    #[error("no prompt group registered under {name:?}")]
    NotFound {
        /// The group the lookup used.
        name: ProfileName,
    },

    /// A delete targeted a group `prompt_templates` rows still key on. The
    /// referencing keys are carried because the caller's next move is to retire
    /// or re-file exactly those rows, and a refusal that named only the group
    /// would leave it hunting for them.
    ///
    /// STATED LIMIT: `summary_granularity` also keys on the group axis and is
    /// NOT consulted here, so a group referenced only by a granularity
    /// declaration deletes and strands that row.
    #[error("prompt group {name:?} is still keyed on by templates {templates:?}")]
    InUse {
        /// The group the delete targeted.
        name: ProfileName,
        /// Every referencing template's key halves, ascending.
        templates: Vec<ReferencingTemplate>,
    },

    /// Storage, reconstruction or contention failure underneath the call.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

/// The non-group half of a `prompt_templates` key, as carried by
/// [`PromptGroupError::InUse`].
///
/// The BODY is deliberately absent: the refusal exists so the declared bodies
/// survive, and reproducing one in a diagnostic is the opposite of that.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ReferencingTemplate {
    /// Node type half of the referencing key.
    pub node_type: String,
    /// Action half of the referencing key.
    pub action: String,
}

/// Why a group delete was refused or failed.
///
/// Its own type rather than a [`PromptGroupError`] variant: the profile
/// reference is a delete-only outcome, and every reader of `group_get` matches
/// [`PromptGroupError`] exhaustively.
#[derive(Debug, Error)]
pub enum GroupDeleteError {
    /// Saved profiles still name this component. Checked before templates, so
    /// the caller learns which profiles to edit first.
    #[error("prompt component {name:?} is still named by profiles {profiles:?}")]
    NamedByProfiles {
        /// The component the delete targeted.
        name: ProfileName,
        /// Every naming profile, ascending.
        profiles: Vec<ProfileName>,
    },
    /// Templates still key on the group, or storage failed.
    #[error(transparent)]
    Group(#[from] PromptGroupError),
}

impl From<SettingsError> for GroupDeleteError {
    fn from(error: SettingsError) -> Self {
        Self::Group(PromptGroupError::Settings(error))
    }
}

/// Why a group create was refused or failed.
///
/// Its own type for the same reason as [`GroupDeleteError`]: a taken name is a
/// create-only outcome.
#[derive(Debug, Error)]
pub enum GroupCreateError {
    /// A group of this name already exists (DL-383 item 2). Refused rather
    /// than merged, so a create never rewrites what someone else declared.
    #[error("a prompt component named {:?} already exists", name.as_str())]
    AlreadyExists {
        /// The name the create used.
        name: ProfileName,
    },
    /// Storage, reconstruction or contention failure.
    #[error(transparent)]
    Settings(#[from] SettingsError),
}

/// One `prompt_groups` row: a group (component) the user declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptGroup {
    /// The declared name, normalized by [`ProfileName::parse`].
    pub name: ProfileName,
    /// What the component is for. `None` is MISSING — a row created before
    /// components carried descriptions — and a listing shows it as missing.
    pub description: Option<Description>,
    /// Last-write time (UTC), set by the repo on every create.
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Registers `name` as a group, stamping `updated_at = now()`.
    ///
    /// The name reaches storage exactly as [`ProfileName`] normalized it, which
    /// is the same key every template write binds — one user-visible group is
    /// one stored key. A new row carries no description, and a listing marks it
    /// missing.
    ///
    /// It judges the name against the rows alone. Every surface a user writes
    /// through uses [`Self::group_create_described`], which also refuses the
    /// name of a shipped component standing beneath the rows.
    ///
    /// # Errors
    /// [`GroupCreateError::AlreadyExists`] when the name is taken; timestamp
    /// formatting, contention past the budget, or driver failures.
    pub async fn group_create(&self, name: &ProfileName) -> Result<(), GroupCreateError> {
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![Value::Text(name.as_str().to_string()), Value::Text(now)];
        let inserted = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "INSERT INTO prompt_groups (name, updated_at)
                     VALUES (?1, ?2)
                     ON CONFLICT(name) DO NOTHING
                     RETURNING name",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        created(name, inserted)
    }

    /// Registers `name` with `description`. Names are unique, checked here
    /// (DL-383 item 2): a taken name is refused and its description kept.
    ///
    /// `shipped` is the shipped prompt definitions standing beneath the rows: a
    /// shipped component with no row is a taken name too, since a body write
    /// and ingest both find it existing. The check and the insert share one
    /// `IMMEDIATE` transaction.
    ///
    /// # Errors
    /// [`GroupCreateError::AlreadyExists`] when the name is taken; timestamp
    /// formatting, contention past the budget, or driver failures.
    pub async fn group_create_described(
        &self,
        shipped: &[ComponentSeed],
        name: &ProfileName,
        description: &Description,
    ) -> Result<(), GroupCreateError> {
        let now = util::now_rfc3339()?;
        let (shipped, name, description) = (shipped.to_vec(), name.clone(), description.clone());
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if shipped_layer_on(&tx, &shipped)?.components.contains(&name) {
                    return Err(GroupCreateError::AlreadyExists { name });
                }
                // The inserted row is counted from RETURNING: the rows a
                // statement returns are its own.
                let inserted = tx
                    .query(
                        "INSERT INTO prompt_groups (name, description, updated_at)
                         VALUES (?1, ?2, ?3)
                         ON CONFLICT(name) DO NOTHING
                         RETURNING name",
                        [
                            Value::Text(name.as_str().to_string()),
                            Value::Text(description.as_str().to_string()),
                            Value::Text(now),
                        ],
                    )
                    .seal()?
                    .len();
                // A refusal drops the transaction open, which rolls it back.
                created(&name, inserted as u64)?;
                Ok(commit_with_lock_retry(tx)?)
            })
            .await
    }

    /// Sets the description of an existing group.
    ///
    /// # Errors
    /// [`PromptGroupError::NotFound`] when the group was never created; storage
    /// failures otherwise.
    pub async fn group_set_description(
        &self,
        name: &ProfileName,
        description: &Description,
    ) -> Result<(), PromptGroupError> {
        let now = util::now_rfc3339()?;
        let params = vec![
            Value::Text(name.as_str().to_string()),
            Value::Text(description.as_str().to_string()),
            Value::Text(now),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE prompt_groups SET description = ?2, updated_at = ?3 WHERE name = ?1
                     RETURNING name",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        if affected == 0 {
            return Err(PromptGroupError::NotFound { name: name.clone() });
        }
        Ok(())
    }

    /// Answers whether `name` was created, reading `prompt_groups` ALONE.
    ///
    /// It consults no template and no granularity row on purpose: a group with
    /// nothing filed under it yet is a real, distinguishable state, and a read
    /// that inferred existence from a referencing row would report it absent.
    ///
    /// # Errors
    /// [`PromptGroupError::NotFound`] when the group was never created;
    /// reconstruction or driver errors otherwise.
    pub async fn group_get(&self, name: &ProfileName) -> Result<PromptGroup, PromptGroupError> {
        let mut rows = self
            .conn()
            .query(
                "SELECT name, updated_at, description FROM prompt_groups WHERE name = ?1",
                [Value::Text(name.as_str().to_string())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(row_to_group(&row)?),
            None => Err(PromptGroupError::NotFound { name: name.clone() }),
        }
    }

    /// Lists every registered group, ascending by name.
    ///
    /// Drained by default; an explicit `limit` is truncation and is REPORTED on
    /// [`Listing::truncated`] (SPEC §1.1.22, no silent caps).
    ///
    /// # Errors
    /// [`SettingsError::LockRetryExhausted`] when contention outlasts the
    /// budget, reconstruction, or driver failures.
    pub async fn group_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<PromptGroup>, SettingsError> {
        list_drained(
            self.conn(),
            "SELECT name, updated_at, description FROM prompt_groups ORDER BY name",
            limit,
            row_to_group,
        )
        .await
    }

    /// Retires `name`, or refuses when a saved profile names it or templates
    /// still key on it. `Ok(false)` means there was nothing registered to
    /// retire.
    ///
    /// The presence probe, both reference scans and the delete run in ONE
    /// `IMMEDIATE` transaction, so no rival can file a template or save a
    /// profile between the scan and the delete — a classify-then-delete pair
    /// would have exactly that window, and the row it stranded is the row this
    /// refusal exists to protect.
    ///
    /// # Errors
    /// [`GroupDeleteError::NamedByProfiles`] when a profile names the group;
    /// [`PromptGroupError::InUse`] when `prompt_templates` rows key on it;
    /// [`SettingsError::LockRetryExhausted`] when contention outlasts the
    /// budget; driver failures otherwise.
    pub async fn group_delete(&self, name: &ProfileName) -> Result<bool, GroupDeleteError> {
        let name = name.clone();
        self.conn()
            .with_conn(move |conn| {
                let key = || Value::Text(name.as_str().to_string());
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;

                let present = tx
                    .query("SELECT 1 FROM prompt_groups WHERE name = ?1", [key()])
                    .seal()?
                    .next()
                    .is_some();
                if !present {
                    return Ok(false);
                }

                let profiles = profiles_naming(&tx, &name)?;
                if !profiles.is_empty() {
                    return Err(GroupDeleteError::NamedByProfiles { name, profiles });
                }

                let rows = tx
                    .query(
                        "SELECT node_type, action FROM prompt_templates
                         WHERE prompt_group = ?1 ORDER BY node_type, action",
                        [key()],
                    )
                    .seal()?;
                let mut templates = Vec::new();
                for row in rows {
                    templates.push(ReferencingTemplate {
                        node_type: row.get(0).seal()?,
                        action: row.get(1).seal()?,
                    });
                }
                if !templates.is_empty() {
                    // The handle drops with the transaction open; the driver
                    // rolls it back, so the refusal mutates nothing.
                    return Err(PromptGroupError::InUse { name, templates }.into());
                }

                tx.execute("DELETE FROM prompt_groups WHERE name = ?1", [key()])
                    .seal()?;
                // A set created again under this name serves nothing until it
                // says so.
                tx.execute(
                    "DELETE FROM prompt_group_types WHERE prompt_group = ?1",
                    [key()],
                )
                .seal()?;
                tx.execute(
                    "DELETE FROM artifact_type_default_prompt WHERE prompt_group = ?1",
                    [key()],
                )
                .seal()?;
                // COMMIT can still be refused (a file on the rollback journal
                // under a reader, a rival in exclusive locking mode), so it
                // acquires through the shared budget rather than surfacing
                // contention as a server fault.
                commit_with_lock_retry(tx)?;
                Ok(true)
            })
            .await
    }
}

/// A conflict-ignoring insert that inserted nothing met a taken name.
fn created(name: &ProfileName, inserted: u64) -> Result<(), GroupCreateError> {
    if inserted == 0 {
        Err(GroupCreateError::AlreadyExists { name: name.clone() })
    } else {
        Ok(())
    }
}

/// Reconstructs a [`PromptGroup`] from a `(name, updated_at, description)` row.
///
/// The stored name is re-parsed rather than wrapped: every write normalizes
/// through [`ProfileName::parse`], so a value that fails here was inserted
/// around the repo and is a corrupt row, not a new spelling to accept silently.
///
/// A corrupt row fails the whole read, naming the row: a listing that skipped
/// it would hide a component from the user choosing between them.
fn row_to_group(row: &Row) -> Result<PromptGroup, SettingsError> {
    let name: String = row.get(0).seal()?;
    let updated_at: String = row.get(1).seal()?;
    let description: String = row.get(2).seal()?;
    Ok(PromptGroup {
        name: ProfileName::parse(&name).map_err(|_| {
            SettingsError::CorruptRow(format!("prompt_groups row {name:?}: unusable name"))
        })?,
        description: stored_description("prompt_groups", &name, &description)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DEFAULT_PROFILE;

    /// A group name no allowlist could hold: it appears in NO source file in
    /// this repository, mixes four scripts, and is a phrase rather than an
    /// identifier. Any compiled vocabulary refuses it.
    fn arbitrary() -> ProfileName {
        ProfileName::parse("kvarnhjul-Ϟ7-θέμα-книга").expect("valid group")
    }

    /// Clause 1. A group is created, listed and deleted, and the existence read
    /// answers WITHOUT any template row — an empty group is present, an
    /// uncreated one is a typed miss, and a deleted one goes back to missing.
    ///
    /// No template is ever written here, so a read that inferred existence from
    /// `prompt_templates` reports the created group ABSENT and this fails.
    #[tokio::test]
    async fn an_empty_group_is_present_and_an_uncreated_one_is_a_typed_miss() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let group = arbitrary();

        match db.group_get(&group).await {
            Err(PromptGroupError::NotFound { name }) => assert_eq!(name, group),
            other => panic!("an uncreated group must miss, got {other:?}"),
        }

        db.group_create(&group).await.expect("create");

        let got = db
            .group_get(&group)
            .await
            .expect("an empty group is present");
        assert_eq!(got.name, group);

        let listing = db.group_list(None).await.expect("list");
        assert!(!listing.truncated);
        assert_eq!(
            listing
                .items
                .iter()
                .map(|g| g.name.clone())
                .collect::<Vec<_>>(),
            vec![group.clone()],
            "the created group is the whole registry"
        );

        assert!(db.group_delete(&group).await.expect("delete"));
        match db.group_get(&group).await {
            Err(PromptGroupError::NotFound { name }) => assert_eq!(name, group),
            other => panic!("a deleted group must miss, got {other:?}"),
        }
        assert!(
            !db.group_delete(&group).await.expect("re-delete"),
            "deleting nothing is Ok(false), never a phantom success"
        );
    }

    /// Clause 2. The arbitrary name round-trips through create, list and get
    /// byte-identically. It is chosen so that no enumeration Hylla could compile
    /// contains it, which is what makes a hardcoded allowlist fail here.
    #[tokio::test]
    async fn an_arbitrary_user_named_group_is_accepted_verbatim() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let group = arbitrary();
        db.group_create(&group).await.expect("create");

        assert_eq!(
            db.group_get(&group).await.expect("get").name.as_str(),
            group.as_str()
        );
        let listing = db.group_list(None).await.expect("list");
        assert_eq!(listing.items.len(), 1);
        assert_eq!(listing.items[0].name.as_str(), group.as_str());
    }

    /// Clause 3. Deleting a referenced group is refused with the typed error
    /// naming the group and EVERY referencing template, and the bodies survive.
    ///
    /// The unreferenced sibling in the same registry is what makes this
    /// discriminate: a delete that refused everything, or that ignored the
    /// reference, fails on one half or the other.
    #[tokio::test]
    async fn deleting_a_referenced_group_is_refused_and_the_bodies_survive() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let group = arbitrary();
        db.group_create(&group).await.expect("create referenced");
        db.group_create(&DEFAULT_PROFILE)
            .await
            .expect("create unreferenced sibling");
        db.prompt_upsert(&[], &group, "code.fn", "summarize", "declared body")
            .await
            .expect("template a");
        db.prompt_upsert(&[], &group, "code.fn", "critique", "another declared body")
            .await
            .expect("template b");

        match db.group_delete(&group).await {
            Err(GroupDeleteError::Group(PromptGroupError::InUse { name, templates })) => {
                assert_eq!(name, group);
                assert_eq!(
                    templates,
                    vec![
                        ReferencingTemplate {
                            node_type: "code.fn".to_owned(),
                            action: "critique".to_owned(),
                        },
                        ReferencingTemplate {
                            node_type: "code.fn".to_owned(),
                            action: "summarize".to_owned(),
                        },
                    ],
                    "the refusal must name every referencing template"
                );
            }
            other => panic!("a referenced group must refuse deletion, got {other:?}"),
        }

        assert_eq!(
            db.prompt_get(&group, "code.fn", "summarize")
                .await
                .expect("body must survive the refusal")
                .template,
            "declared body"
        );
        assert!(
            db.group_get(&group).await.is_ok(),
            "a refused delete must not retire the group either"
        );

        assert!(
            db.group_delete(&DEFAULT_PROFILE)
                .await
                .expect("an unreferenced group still deletes"),
        );
    }

    /// Clause 4. The registry keys on the SAME spelling the migration carries
    /// surviving templates onto — one reserved default, not two.
    ///
    /// A real pre-group file is migrated, so the group under test is the one the
    /// migrator BOUND rather than one this test restated: creating it through
    /// [`DEFAULT_PROFILE`] then makes the carried row a reference the delete
    /// refuses, which only holds if the two spellings are identical.
    #[tokio::test]
    async fn the_registry_keys_on_the_group_the_migration_carries_rows_onto() {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        {
            let conn = crate::db::Connection::open(path.as_std_path())
                .await
                .expect("open");
            conn.execute_batch(
                "CREATE TABLE settings (key TEXT PRIMARY KEY NOT NULL, \
                 value TEXT NOT NULL, updated_at TEXT NOT NULL); \
                 CREATE TABLE prompt_templates (node_type TEXT NOT NULL, \
                 action TEXT NOT NULL, template TEXT NOT NULL, \
                 updated_at TEXT NOT NULL, PRIMARY KEY (node_type, action)); \
                 INSERT INTO prompt_templates VALUES \
                 ('function', 'summarize', 'pre-group body', '2020-01-01T00:00:00Z'); \
                 PRAGMA user_version = 1;",
            )
            .await
            .expect("seed pre-group file");
        }

        let db = SettingsDb::open(&path).await.expect("migrate");
        let carried = db
            .prompt_list(None, None)
            .await
            .expect("list")
            .items
            .pop()
            .expect("the surviving row");
        assert_eq!(
            carried.prompt_group, *DEFAULT_PROFILE,
            "the migrator binds the reserved default, never a restated literal"
        );

        // A fresh registry mints nothing: the default exists only once someone
        // creates it, which is why there is no second spelling to drift.
        assert!(db.group_list(None).await.expect("list").items.is_empty());

        db.group_create(&DEFAULT_PROFILE).await.expect("create");
        match db.group_delete(&DEFAULT_PROFILE).await {
            Err(GroupDeleteError::Group(PromptGroupError::InUse { name, templates })) => {
                assert_eq!(name, *DEFAULT_PROFILE);
                assert_eq!(
                    templates,
                    vec![ReferencingTemplate {
                        node_type: "function".to_owned(),
                        action: "summarize".to_owned(),
                    }],
                    "the carried row must reference the registry's default group"
                );
            }
            other => panic!("the carried row must be seen as a reference, got {other:?}"),
        }
    }

    fn describe(text: &str) -> Description {
        Description::parse(text).expect("description")
    }

    /// A component round-trips its description through create, get, list and
    /// update. A row created without one lists as MISSING, not hidden, and a
    /// plain re-create never wipes a description already given.
    #[tokio::test]
    async fn a_component_round_trips_its_description_and_a_missing_one_is_listed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let described = arbitrary();
        let bare = ProfileName::parse("bare").expect("name");

        db.group_create_described(&[], &described, &describe("Prompts for math books."))
            .await
            .expect("create described");
        db.group_create(&bare).await.expect("create bare");

        assert_eq!(
            db.group_get(&described)
                .await
                .expect("get")
                .description
                .map(|d| d.as_str().to_owned()),
            Some("Prompts for math books.".to_owned())
        );
        let listing = db.group_list(None).await.expect("list");
        let missing: Vec<&str> = listing
            .items
            .iter()
            .filter(|g| g.description.is_none())
            .map(|g| g.name.as_str())
            .collect();
        assert_eq!(listing.items.len(), 2, "the undescribed row must be listed");
        assert_eq!(missing, vec!["bare"]);

        // DL-383 item 2: names are unique, checked at creation. Both creates
        // refuse a taken name and leave the stored description as it was.
        match db.group_create(&described).await {
            Err(GroupCreateError::AlreadyExists { name }) => assert_eq!(name, described),
            other => panic!("a plain re-create must refuse, got {other:?}"),
        }
        let err = db
            .group_create_described(&[], &described, &describe("Someone else's text."))
            .await
            .expect_err("a described re-create must refuse");
        assert!(
            matches!(&err, GroupCreateError::AlreadyExists { name } if *name == described),
            "{err:?}"
        );
        assert!(err.to_string().contains(described.as_str()), "{err}");
        assert_eq!(
            db.group_get(&described).await.expect("get").description,
            Some(describe("Prompts for math books.")),
            "a refused re-create must not touch the description"
        );
        assert_eq!(
            db.group_list(None).await.expect("list").items.len(),
            2,
            "a refused re-create must not add a row"
        );

        db.group_set_description(&bare, &describe("Now described."))
            .await
            .expect("set description");
        assert_eq!(
            db.group_get(&bare).await.expect("get").description,
            Some(describe("Now described."))
        );

        let absent = ProfileName::parse("never-created").expect("name");
        match db.group_set_description(&absent, &describe("x")).await {
            Err(PromptGroupError::NotFound { name }) => assert_eq!(name, absent),
            other => panic!("describing an absent group must miss, got {other:?}"),
        }
        assert!(
            db.group_get(&absent).await.is_err(),
            "a refused describe must not create the group"
        );
    }

    /// A shipped component standing beneath the rows is a taken name before any
    /// seed wrote its row, exactly as a body write finds it existing: the create
    /// is refused and writes nothing. Once a user deleted the seeded row the
    /// shipped component no longer stands, and the same create goes through.
    #[tokio::test]
    async fn a_standing_shipped_component_is_a_taken_name() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let rust = ProfileName::parse("rust").expect("name");
        let shipped = [ComponentSeed {
            name: rust.clone(),
            description: describe("shipped rust"),
            bodies: Vec::new(),
        }];

        match db
            .group_create_described(&shipped, &rust, &describe("mine"))
            .await
        {
            Err(GroupCreateError::AlreadyExists { name }) => assert_eq!(name, rust),
            other => panic!("a standing shipped name must be taken, got {other:?}"),
        }
        assert!(
            db.group_get(&rust).await.is_err(),
            "a refused create wrote a row"
        );

        db.seed_prompt_defaults(&shipped, &[]).await.expect("seed");
        assert!(db.group_delete(&rust).await.expect("user deletes it"));
        db.group_create_described(&shipped, &rust, &describe("mine"))
            .await
            .expect("a deleted shipped name is free");
        assert_eq!(
            db.group_get(&rust).await.expect("get").description,
            Some(describe("mine"))
        );
    }

    /// A hand-edited description that shows nothing fails the listing LOUD,
    /// and the error names the row so it can be found. Its sibling is valid,
    /// so a message naming the wrong row fails here too.
    #[tokio::test]
    async fn a_hand_edited_blank_description_fails_the_list_naming_the_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.group_create_described(
            &[],
            &ProfileName::parse("aaa-fine").expect("name"),
            &describe("ok"),
        )
        .await
        .expect("valid sibling");
        db.conn()
            .execute(
                "INSERT INTO prompt_groups (name, description, updated_at)
                 VALUES ('hand-edited', ' ', '2020-01-01T00:00:00Z')",
                (),
            )
            .await
            .expect("raw row");

        let err = db.group_list(None).await.expect_err("corrupt row");
        match &err {
            SettingsError::CorruptRow(message) => {
                assert!(message.contains("\"hand-edited\""), "{message}");
                assert!(!message.contains("aaa-fine"), "{message}");
            }
            other => panic!("expected a corrupt-row error, got {other:?}"),
        }
    }

    /// A component a saved profile names cannot be deleted, and the refusal
    /// names EVERY naming profile. Once the profiles let go, it deletes. The
    /// component here holds no template, so only the profile reference can
    /// refuse.
    #[tokio::test]
    async fn a_component_a_profile_names_cannot_be_deleted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let component = arbitrary();
        let other = ProfileName::parse("other").expect("name");
        db.group_create_described(&[], &component, &describe("shared"))
            .await
            .expect("component");
        db.group_create_described(&[], &other, &describe("other"))
            .await
            .expect("other");
        let books = ProfileName::parse("books").expect("name");
        let algebra = ProfileName::parse("algebra-books").expect("name");
        let unrelated = ProfileName::parse("unrelated").expect("name");
        db.profile_create(
            &[],
            &books,
            &describe("books"),
            &[other.clone(), component.clone()],
        )
        .await
        .expect("books");
        db.profile_create(
            &[],
            &algebra,
            &describe("algebra"),
            std::slice::from_ref(&component),
        )
        .await
        .expect("algebra");
        db.profile_create(
            &[],
            &unrelated,
            &describe("unrelated"),
            std::slice::from_ref(&other),
        )
        .await
        .expect("unrelated");

        match db.group_delete(&component).await {
            Err(GroupDeleteError::NamedByProfiles { name, profiles }) => {
                assert_eq!(name, component);
                assert_eq!(profiles, vec![algebra.clone(), books.clone()]);
            }
            other => panic!("a named component must refuse deletion, got {other:?}"),
        }
        assert!(db.group_get(&component).await.is_ok(), "refusal deleted it");

        assert!(db.profile_delete(&algebra).await.expect("delete algebra"));
        db.profile_update(
            &[],
            &books,
            &describe("books"),
            std::slice::from_ref(&other),
        )
        .await
        .expect("books lets go");
        assert!(
            db.group_delete(&component)
                .await
                .expect("an unnamed component deletes")
        );
    }
}
