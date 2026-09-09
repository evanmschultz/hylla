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
//! Deleting a group templates still reference is REFUSED, naming them. Cascading
//! would destroy declared bodies and orphaning would leave rows keyed on a group
//! no read resolves; the refusal is the only option that loses nothing.

use libsql::{Row, TransactionBehavior, Value};
use thiserror::Error;
use time::OffsetDateTime;

use crate::retry::{begin_with_lock_retry, execute_with_lock_retry};
use crate::util::{self, Listing, list_drained};
use crate::{ProfileName, SettingsDb, SettingsError};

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

/// One `prompt_groups` row: a group the user declared.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptGroup {
    /// The declared name, normalized by [`ProfileName::parse`].
    pub name: ProfileName,
    /// Last-write time (UTC), set by the repo on every create.
    pub updated_at: OffsetDateTime,
}

impl SettingsDb {
    /// Registers `name` as a group, stamping `updated_at = now()`.
    ///
    /// Idempotent: re-creating an existing group refreshes the stamp rather than
    /// failing, so a surface that cannot tell whether it already created the
    /// group is not forced to guess. The name reaches storage exactly as
    /// [`ProfileName`] normalized it, which is the same key every template write
    /// binds — one user-visible group is one stored key.
    ///
    /// # Errors
    /// Timestamp formatting, contention past the budget, or driver failures.
    pub async fn group_create(&self, name: &ProfileName) -> Result<(), SettingsError> {
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![Value::Text(name.as_str().to_string()), Value::Text(now)];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO prompt_groups (name, updated_at)
                     VALUES (?1, ?2)
                     ON CONFLICT(name) DO UPDATE SET updated_at = excluded.updated_at",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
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
                "SELECT name, updated_at FROM prompt_groups WHERE name = ?1",
                [Value::Text(name.as_str().to_string())],
            )
            .await
            .map_err(SettingsError::from)?;
        match rows.next().await.map_err(SettingsError::from)? {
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
            "SELECT name, updated_at FROM prompt_groups ORDER BY name",
            limit,
            row_to_group,
        )
        .await
    }

    /// Retires `name`, or refuses when templates still key on it. `Ok(false)`
    /// means there was nothing registered to retire.
    ///
    /// The presence probe, the reference scan and the delete run in ONE
    /// `IMMEDIATE` transaction, so no rival can file a template between the scan
    /// and the delete — a classify-then-delete pair would have exactly that
    /// window, and the row it stranded is the row this refusal exists to protect.
    ///
    /// # Errors
    /// [`PromptGroupError::InUse`] when `prompt_templates` rows still key on the
    /// group; [`SettingsError::LockRetryExhausted`] when contention outlasts the
    /// budget; driver failures otherwise.
    pub async fn group_delete(&self, name: &ProfileName) -> Result<bool, PromptGroupError> {
        let key = || Value::Text(name.as_str().to_string());
        let tx = begin_with_lock_retry(self.conn(), TransactionBehavior::Immediate, |_| {
            std::future::ready(())
        })
        .await?;

        let mut rows = tx
            .query("SELECT 1 FROM prompt_groups WHERE name = ?1", [key()])
            .await
            .map_err(SettingsError::from)?;
        let present = rows.next().await.map_err(SettingsError::from)?.is_some();
        drop(rows); // Undrained cursor => `database is locked` on the next write.
        if !present {
            return Ok(false);
        }

        let mut rows = tx
            .query(
                "SELECT node_type, action FROM prompt_templates
                 WHERE prompt_group = ?1 ORDER BY node_type, action",
                [key()],
            )
            .await
            .map_err(SettingsError::from)?;
        let mut templates = Vec::new();
        while let Some(row) = rows.next().await.map_err(SettingsError::from)? {
            templates.push(ReferencingTemplate {
                node_type: row.get(0).map_err(SettingsError::from)?,
                action: row.get(1).map_err(SettingsError::from)?,
            });
        }
        drop(rows);
        if !templates.is_empty() {
            // The handle drops with the transaction open; the driver rolls it
            // back, so the refusal mutates nothing.
            return Err(PromptGroupError::InUse {
                name: name.clone(),
                templates,
            });
        }

        tx.execute("DELETE FROM prompt_groups WHERE name = ?1", [key()])
            .await
            .map_err(SettingsError::from)?;
        // COMMIT upgrades to EXCLUSIVE under `journal_mode=delete` and a
        // concurrent reader refuses it, so it acquires through the shared budget
        // rather than surfacing contention as a server fault.
        execute_with_lock_retry(|| tx.execute("COMMIT", ()), |_| std::future::ready(())).await?;
        Ok(true)
    }
}

/// Reconstructs a [`PromptGroup`] from a `(name, updated_at)` row.
///
/// The stored name is re-parsed rather than wrapped: every write normalizes
/// through [`ProfileName::parse`], so a value that fails here was inserted
/// around the repo and is a corrupt row, not a new spelling to accept silently.
fn row_to_group(row: &Row) -> Result<PromptGroup, SettingsError> {
    let name: String = row.get(0)?;
    let updated_at: String = row.get(1)?;
    Ok(PromptGroup {
        name: ProfileName::parse(&name).map_err(|_| {
            SettingsError::CorruptRow("prompt_groups row has an unusable name".to_owned())
        })?,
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
        db.prompt_upsert(&group, "code.fn", "summarize", "declared body")
            .await
            .expect("template a");
        db.prompt_upsert(&group, "code.fn", "critique", "another declared body")
            .await
            .expect("template b");

        match db.group_delete(&group).await {
            Err(PromptGroupError::InUse { name, templates }) => {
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
            let raw = libsql::Builder::new_local(path.as_std_path())
                .build()
                .await
                .expect("build");
            let conn = raw.connect().expect("connect");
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
            Err(PromptGroupError::InUse { name, templates }) => {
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
}
