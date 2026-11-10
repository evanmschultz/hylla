//! Who is on the board, by name: each session that has bound a
//! `--board-channel` is one identity with its own UUID, and an alias is an
//! older name that means that identity (DL-438 item 5, DL-619).
//!
//! The aliases are one declared `settings` row ([`BOARD_ALIASES_KEY`]),
//! shipped as seeded, editable data (`seed/board_aliases.json`), never a
//! compiled name. Each identity is its own row under
//! [`BOARD_IDENTITY_KEY_PREFIX`], so two sessions binding at once never
//! overwrite each other, and a name bound again keeps its first UUID.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`BoardAliases`].
pub const BOARD_ALIASES_KEY: &str = "board.aliases";

/// The prefix of each identity's `settings` key; the name follows it.
pub const BOARD_IDENTITY_KEY_PREFIX: &str = "board.identity.";

const SEED_BOARD_ALIASES: &str = include_str!("../seed/board_aliases.json");

/// Older names, each meaning the identity it maps to.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardAliases {
    /// Alias to the name it stands for.
    pub aliases: BTreeMap<String, String>,
}

impl BoardAliases {
    /// Refuses a name outside the board's character set, an alias of itself,
    /// and an alias of an alias, which would leave a name meaning two things.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardNames`] saying which.
    pub fn check(&self) -> Result<(), SettingsError> {
        let refuse = |reason: String| Err(SettingsError::InvalidBoardNames { reason });
        for (alias, name) in &self.aliases {
            for each in [alias, name] {
                if !hylla_config::is_board_name(each) {
                    return refuse(format!(
                        "{each:?} holds something other than lowercase ASCII letters, digits, '-', '_' and '.'"
                    ));
                }
            }
            if alias == name {
                return refuse(format!("{alias:?} is an alias of itself"));
            }
            if self.aliases.contains_key(name) {
                return refuse(format!(
                    "{alias:?} points at {name:?}, which is itself an alias"
                ));
            }
        }
        Ok(())
    }
}

/// The shipped aliases, parsed and checked; a malformed seed is a build
/// defect surfaced as a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the seed does not parse;
/// [`SettingsError::InvalidBoardNames`] when it would be refused.
pub fn shipped_board_aliases() -> Result<BoardAliases, SettingsError> {
    let shipped: BoardAliases = serde_json::from_str(SEED_BOARD_ALIASES)?;
    shipped.check()?;
    Ok(shipped)
}

/// One session on the board: the name it binds and the UUID that name means.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardIdentity {
    /// The name it is addressed by and writes as.
    pub name: String,
    /// Its id, kept across every later bind of the same name.
    pub uuid: String,
    /// When the name was first bound, RFC 3339.
    pub bound_at: String,
    /// When a session last connected under the name, RFC 3339: its latest
    /// bind, or a running session's latest mark that it is still there.
    pub last_seen: String,
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredIdentity {
    uuid: String,
    bound_at: String,
    /// Absent on a row bound before the time was kept: its bind is the last
    /// connection known.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_seen: Option<String>,
}

/// The prefix of the `settings` key that holds the id of a writer that never
/// bound a session; the name follows it.
pub const BOARD_AUTHOR_KEY_PREFIX: &str = "board.author.";

/// The id a name writes under when no session binds it.
#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredAuthor {
    uuid: String,
}

/// Every name the board knows, read at one moment: the aliases and the
/// identities they lead to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardNames {
    aliases: BTreeMap<String, String>,
    identities: BTreeMap<String, BoardIdentity>,
    /// The id each name no session binds writes under, by name.
    authors: BTreeMap<String, String>,
}

impl BoardNames {
    /// Names from `aliases` and `identities` as given.
    #[must_use]
    pub fn new(aliases: BoardAliases, identities: Vec<BoardIdentity>) -> Self {
        Self {
            aliases: aliases.aliases,
            identities: identities
                .into_iter()
                .map(|i| (i.name.clone(), i))
                .collect(),
            authors: BTreeMap::new(),
        }
    }

    /// The same names, also knowing the id each writer no session binds
    /// writes under, as `(name, id)` pairs.
    #[must_use]
    pub fn with_authors(mut self, authors: impl IntoIterator<Item = (String, String)>) -> Self {
        self.authors = authors.into_iter().collect();
        self
    }

    /// The name that writes under `id` now: a bound session's, else a
    /// writer's no session binds. A link stores only the id, so this is how
    /// a screen says who it tags.
    #[must_use]
    pub fn name_of_id(&self, id: &str) -> Option<&str> {
        self.identities
            .values()
            .find(|i| i.uuid.eq_ignore_ascii_case(id))
            .map(|i| i.name.as_str())
            .or_else(|| {
                self.authors
                    .iter()
                    .find(|(name, uuid)| {
                        uuid.eq_ignore_ascii_case(id) && !self.identities.contains_key(*name)
                    })
                    .map(|(name, _)| name.as_str())
            })
    }

    /// The current name `name` means: what it is an alias of, else itself.
    #[must_use]
    pub fn current<'a>(&'a self, name: &'a str) -> &'a str {
        self.aliases.get(name).map_or(name, String::as_str)
    }

    /// `name`'s current name and every alias of it, the current name first.
    #[must_use]
    pub fn all_names_of(&self, name: &str) -> Vec<String> {
        let current = self.current(name);
        std::iter::once(current.to_owned())
            .chain(
                self.aliases
                    .iter()
                    .filter(|(_, to)| to.as_str() == current)
                    .map(|(alias, _)| alias.clone()),
            )
            .collect()
    }

    /// The identity `name` means, through its alias when it is one.
    #[must_use]
    pub fn identity(&self, name: &str) -> Option<&BoardIdentity> {
        self.identities.get(self.current(name))
    }

    /// The id `name` writes under now, through its alias when it is one: the
    /// bound session's, else the id kept for a writer no session binds, as
    /// [`SettingsDb::board_author_id`] answers it.
    #[must_use]
    pub fn id_of(&self, name: &str) -> Option<&str> {
        let current = self.current(name);
        self.identities
            .get(current)
            .map(|i| i.uuid.as_str())
            .or_else(|| self.authors.get(current).map(String::as_str))
    }

    /// Every identity, by name.
    pub fn identities(&self) -> impl Iterator<Item = &BoardIdentity> {
        self.identities.values()
    }

    /// Every alias and the name it stands for.
    #[must_use]
    pub fn aliases(&self) -> &BTreeMap<String, String> {
        &self.aliases
    }
}

fn identity_key(name: &str) -> String {
    format!("{BOARD_IDENTITY_KEY_PREFIX}{name}")
}

fn author_key(name: &str) -> String {
    format!("{BOARD_AUTHOR_KEY_PREFIX}{name}")
}

fn identity_of(name: String, key: &str, value: Json) -> Result<BoardIdentity, SettingsError> {
    let stored: StoredIdentity = serde_json::from_value(value)
        .map_err(|e| SettingsError::CorruptRow(format!("settings `{key}`: {e}")))?;
    Ok(BoardIdentity {
        name,
        uuid: stored.uuid,
        last_seen: stored.last_seen.unwrap_or_else(|| stored.bound_at.clone()),
        bound_at: stored.bound_at,
    })
}

impl SettingsDb {
    /// Writes the shipped aliases unless they were seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_aliases(&self) -> Result<usize, SettingsError> {
        self.write_board_aliases(&shipped_board_aliases()?, true)
            .await
    }

    async fn write_board_aliases(
        &self,
        aliases: &BoardAliases,
        seed: bool,
    ) -> Result<usize, SettingsError> {
        aliases.check()?;
        let value = serde_json::to_string(aliases)?;
        if !seed {
            let now = util::now_rfc3339()?;
            crate::retry::execute_with_lock_retry(
                || self.conn().execute(
                    "INSERT INTO settings(key,value,updated_at) VALUES(?1,?2,?3)
                     ON CONFLICT(key) DO UPDATE SET value=excluded.value,updated_at=excluded.updated_at",
                    [crate::db::Value::Text(BOARD_ALIASES_KEY.into()),
                     crate::db::Value::Text(value.clone()), crate::db::Value::Text(now.clone())],
                ),
                |_| std::future::ready(()),
            ).await?;
            return Ok(1);
        }
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_ALIASES_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_ALIASES_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared aliases; none when the row is absent.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not parse or that
    /// [`BoardAliases::check`] refuses; driver failures otherwise.
    pub async fn board_aliases(&self) -> Result<BoardAliases, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_ALIASES_KEY).await? else {
            return Ok(BoardAliases::default());
        };
        let corrupt = |e: &dyn std::fmt::Display| {
            SettingsError::CorruptRow(format!("settings `{BOARD_ALIASES_KEY}`: {e}"))
        };
        let declared: BoardAliases =
            serde_json::from_value(entry.value).map_err(|e| corrupt(&e))?;
        declared.check().map_err(|e| corrupt(&e))?;
        Ok(declared)
    }

    /// Declares the aliases, replacing any earlier declaration. An alias that
    /// is already a bound identity's own name is refused, since that name
    /// would then mean two sessions. So is one making the declared queue's
    /// holder and writer one name, which [`BoardQueue::check`](crate::BoardQueue::check)
    /// cannot see, and one touching the name the queue writes as. A refused
    /// declaration writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardNames`],
    /// [`SettingsError::InvalidBoardQueue`], a corrupt queue row, serialization,
    /// timestamp, or driver failures.
    pub async fn board_aliases_set(&self, aliases: &BoardAliases) -> Result<(), SettingsError> {
        aliases.check()?;
        for identity in self.board_identities().await? {
            if let Some(to) = aliases.aliases.get(&identity.name) {
                return Err(SettingsError::InvalidBoardNames {
                    reason: format!(
                        "{:?} is a bound session's own name, so it cannot also mean {to:?}",
                        identity.name
                    ),
                });
            }
        }
        if let Some(queue) = self.board_queue().await? {
            // A holder and writer that differ as text become one name only through
            // an alias with the writer on one side, which this refuses.
            queue.check_aliases(aliases)?;
        }
        self.write_board_aliases(aliases, false).await?;
        Ok(())
    }

    /// Records that a session connected as `name`, stamping it as seen now.
    /// A name never bound before takes the id it already wrote under, else
    /// `uuid`; a name bound again keeps its first id. Answers the identity
    /// as stored.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardNames`] for a name outside the board's
    /// character set, a blank `uuid`, or a name the aliases declare as
    /// another's; driver failures otherwise.
    pub async fn board_identity_bind(
        &self,
        name: &str,
        uuid: &str,
    ) -> Result<BoardIdentity, SettingsError> {
        if !hylla_config::is_board_name(name) {
            return Err(SettingsError::InvalidBoardNames {
                reason: format!(
                    "{name:?} holds something other than lowercase ASCII letters, digits, '-', '_' and '.'"
                ),
            });
        }
        if uuid.trim().is_empty() {
            return Err(SettingsError::InvalidBoardNames {
                reason: format!("{name:?} was bound with a blank id"),
            });
        }
        if let Some(to) = self.board_aliases().await?.aliases.get(name) {
            return Err(SettingsError::InvalidBoardNames {
                reason: format!("{name:?} is an alias of {to:?}; bind {to:?} instead"),
            });
        }
        let key = identity_key(name);
        let now = util::now_rfc3339()?;
        if let Some(entry) = self.setting_get(&key).await? {
            let mut stored = identity_of(name.to_owned(), &key, entry.value)?;
            stored.last_seen = now;
            self.setting_set(
                &key,
                &serde_json::to_value(StoredIdentity {
                    uuid: stored.uuid.clone(),
                    bound_at: stored.bound_at.clone(),
                    last_seen: Some(stored.last_seen.clone()),
                })?,
            )
            .await?;
            return Ok(stored);
        }
        let uuid = match self.stored_author(name).await? {
            Some(wrote_as) => wrote_as,
            None => uuid.to_owned(),
        };
        let fresh = StoredIdentity {
            uuid,
            bound_at: now.clone(),
            last_seen: Some(now),
        };
        self.setting_create(&key, &serde_json::to_value(&fresh)?)
            .await?;
        self.board_identity(name).await?.ok_or_else(|| {
            SettingsError::CorruptRow(format!(
                "settings `{key}` is gone just after it was written"
            ))
        })
    }

    /// The identity bound as `name` itself, aliases not followed.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not parse; driver
    /// failures otherwise.
    pub async fn board_identity(&self, name: &str) -> Result<Option<BoardIdentity>, SettingsError> {
        let key = identity_key(name);
        self.setting_get(&key)
            .await?
            .map(|entry| identity_of(name.to_owned(), &key, entry.value))
            .transpose()
    }

    /// Takes `name` off the board: its session is no longer listed, and the
    /// next session or writer to use the name gets a new id. Items it already
    /// wrote keep the id they were written under. Answers what was removed.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardNames`] when no session is bound as
    /// `name` or as the name it is an alias of; driver failures otherwise.
    pub async fn board_identity_remove(&self, name: &str) -> Result<BoardIdentity, SettingsError> {
        let names = self.board_names().await?;
        let current = names.current(name).to_owned();
        let Some(removed) = self.board_identity(&current).await? else {
            return Err(SettingsError::InvalidBoardNames {
                reason: format!("no session on this board is called {name:?}"),
            });
        };
        self.setting_delete(&identity_key(&current)).await?;
        self.setting_delete(&author_key(&current)).await?;
        Ok(removed)
    }

    /// The id `name` writes under: through its alias, the bound session's id,
    /// else the id it wrote under before, else `fresh`, kept from now on, so
    /// every item a name writes carries one id until the name is removed
    /// (DL-438 item 5).
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardNames`] for a blank `fresh`;
    /// [`SettingsError::CorruptRow`] for a row that does not parse; driver
    /// failures otherwise.
    pub async fn board_author_id(&self, name: &str, fresh: &str) -> Result<String, SettingsError> {
        let aliases = self.board_aliases().await?;
        let current = aliases.aliases.get(name).map_or(name, String::as_str);
        if let Some(bound) = self.board_identity(current).await? {
            return Ok(bound.uuid);
        }
        if let Some(wrote_as) = self.stored_author(current).await? {
            return Ok(wrote_as);
        }
        if fresh.trim().is_empty() {
            return Err(SettingsError::InvalidBoardNames {
                reason: format!("{current:?} was given a blank id"),
            });
        }
        let row = StoredAuthor {
            uuid: fresh.to_owned(),
        };
        self.setting_create(&author_key(current), &serde_json::to_value(&row)?)
            .await?;
        // A rival writer may have created it first: its id is the one kept.
        self.stored_author(current).await?.ok_or_else(|| {
            SettingsError::CorruptRow(format!(
                "settings `{}` is gone just after it was written",
                author_key(current)
            ))
        })
    }

    async fn stored_author(&self, name: &str) -> Result<Option<String>, SettingsError> {
        let key = author_key(name);
        let Some(entry) = self.setting_get(&key).await? else {
            return Ok(None);
        };
        let stored: StoredAuthor = serde_json::from_value(entry.value)
            .map_err(|e| SettingsError::CorruptRow(format!("settings `{key}`: {e}")))?;
        Ok(Some(stored.uuid))
    }

    /// Every bound identity, by name.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] naming a row that does not parse;
    /// driver failures otherwise.
    pub async fn board_identities(&self) -> Result<Vec<BoardIdentity>, SettingsError> {
        let rows = self.setting_list_prefix(BOARD_IDENTITY_KEY_PREFIX).await?;
        rows.items
            .into_iter()
            .filter_map(|entry| {
                let name = entry
                    .key
                    .strip_prefix(BOARD_IDENTITY_KEY_PREFIX)?
                    .to_owned();
                Some(identity_of(name, &entry.key, entry.value))
            })
            .collect()
    }

    /// Every writer no session binds, with the id it writes under, by name.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] naming a row that does not parse;
    /// driver failures otherwise.
    pub async fn board_authors(&self) -> Result<Vec<(String, String)>, SettingsError> {
        let rows = self.setting_list_prefix(BOARD_AUTHOR_KEY_PREFIX).await?;
        rows.items
            .into_iter()
            .filter_map(|entry| {
                let name = entry.key.strip_prefix(BOARD_AUTHOR_KEY_PREFIX)?.to_owned();
                Some(
                    serde_json::from_value::<StoredAuthor>(entry.value)
                        .map(|stored| (name, stored.uuid))
                        .map_err(|e| {
                            SettingsError::CorruptRow(format!("settings `{}`: {e}", entry.key))
                        }),
                )
            })
            .collect()
    }

    /// The aliases, identities and writers' ids, read together.
    ///
    /// # Errors
    /// As [`Self::board_aliases`], [`Self::board_identities`] and
    /// [`Self::board_authors`].
    pub async fn board_names(&self) -> Result<BoardNames, SettingsError> {
        Ok(
            BoardNames::new(self.board_aliases().await?, self.board_identities().await?)
                .with_authors(self.board_authors().await?),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn aliases(pairs: &[(&str, &str)]) -> BoardAliases {
        BoardAliases {
            aliases: pairs
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect(),
        }
    }

    #[tokio::test]
    async fn successful_alias_set_is_committed_for_a_fresh_connection() {
        let dir = tempfile::tempdir().unwrap();
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).unwrap();
        let db = SettingsDb::open(&path).await.unwrap();
        let expected = aliases(&[("old", "new")]);
        db.board_aliases_set(&expected).await.unwrap();
        let fresh = SettingsDb::open(&path).await.unwrap();
        assert_eq!(fresh.board_aliases().await.unwrap(), expected);
    }

    /// The shipped aliases land once; a later seed keeps the user's edit.
    #[tokio::test]
    async fn the_seed_declares_the_shipped_aliases_once() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.board_aliases().await.expect("read"),
            BoardAliases::default()
        );
        assert_eq!(db.seed_default_board_aliases().await.expect("seed"), 1);
        let names = db.board_names().await.expect("names");
        assert_eq!(names.current("orchestrator"), "orch");
        assert_eq!(names.current("hylla-main"), "orch");
        assert_eq!(names.current("planner"), "planner");
        let edited = aliases(&[("orchestrator", "orch")]);
        db.board_aliases_set(&edited).await.expect("edit");
        db.seed_default_board_aliases().await.expect("reseed");
        assert_eq!(db.board_aliases().await.expect("read"), edited);
    }

    /// A self-alias, an alias of an alias, a name outside the set, and an
    /// alias taking a bound session's own name are each refused, and the
    /// declaration stays as it was.
    #[tokio::test]
    async fn an_alias_that_would_make_a_name_mean_two_things_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_aliases().await.expect("seed");
        db.board_identity_bind("planner", "u-planner")
            .await
            .expect("bind");
        let before = db.board_aliases().await.expect("read");
        for bad in [
            aliases(&[("orch", "orch")]),
            aliases(&[("a", "b"), ("b", "c")]),
            aliases(&[("Orchestrator", "orch")]),
            aliases(&[("x", "")]),
            aliases(&[("planner", "orch")]),
        ] {
            let e = db.board_aliases_set(&bad).await.expect_err("refused");
            assert!(
                matches!(e, SettingsError::InvalidBoardNames { .. }),
                "{bad:?}: {e:?}"
            );
            assert_eq!(db.board_aliases().await.expect("read"), before, "{bad:?}");
        }
    }

    /// An alias making the queue's holder and writer one name would leave the
    /// holder deaf to every escalation, so it is refused in either direction and
    /// the declaration stays as it was. An unrelated alias lands.
    #[tokio::test]
    async fn an_alias_collapsing_the_queues_holder_and_writer_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_aliases().await.expect("seed aliases");
        db.seed_default_board_queue().await.expect("seed queue");
        let before = db.board_aliases().await.expect("read");
        for bad in [aliases(&[("queue", "orch")]), aliases(&[("orch", "queue")])] {
            let e = db.board_aliases_set(&bad).await.expect_err("refused");
            assert!(
                matches!(e, SettingsError::InvalidBoardQueue { .. }),
                "{bad:?}: {e:?}"
            );
            assert_eq!(db.board_aliases().await.expect("read"), before, "{bad:?}");
        }
        let fine = aliases(&[("b-old", "b-new")]);
        db.board_aliases_set(&fine).await.expect("the control");
        assert_eq!(db.board_aliases().await.expect("read"), fine);
    }

    /// An alias making a session mean the queue's writer would leave that session
    /// deaf to its own work, and aliasing the writer away would lose its name, so
    /// each is refused and the declaration stays as it was. An unrelated alias lands.
    #[tokio::test]
    async fn an_alias_touching_the_queues_writer_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_queue().await.expect("seed queue");
        let before = db.board_aliases().await.expect("read");
        for (alias, name) in [("b-old", "queue"), ("queue", "b-new")] {
            let bad = aliases(&[(alias, name)]);
            let e = db.board_aliases_set(&bad).await.expect_err("refused");
            assert!(
                matches!(e, SettingsError::InvalidBoardQueue { .. }),
                "{bad:?}: {e:?}"
            );
            let said = e.to_string();
            assert!(said.contains(&format!("{alias:?} of {name:?}")), "{said}");
            assert_eq!(db.board_aliases().await.expect("read"), before, "{bad:?}");
        }
        let fine = aliases(&[("b-old", "b-new")]);
        db.board_aliases_set(&fine).await.expect("the control");
        assert_eq!(db.board_aliases().await.expect("read"), fine);
    }

    /// With no queue declared the writer has no name yet, so the alias lands.
    #[tokio::test]
    async fn an_alias_of_the_shipped_writer_with_no_queue_declared_lands() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let edited = aliases(&[("b-old", "queue")]);
        db.board_aliases_set(&edited).await.expect("lands");
        assert_eq!(db.board_aliases().await.expect("read"), edited);
    }

    /// With no queue declared there is nothing to collapse, so the alias lands.
    #[tokio::test]
    async fn an_alias_with_no_queue_declared_has_nothing_to_collapse() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let edited = aliases(&[("queue", "orch")]);
        db.board_aliases_set(&edited).await.expect("lands");
        assert_eq!(db.board_aliases().await.expect("read"), edited);
    }

    /// A name bound twice keeps its first id; a second name gets its own; an
    /// alias cannot be bound; every alias of a name leads to its identity.
    #[tokio::test]
    async fn a_name_keeps_one_id_and_its_aliases_lead_to_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_aliases().await.expect("seed");
        let first = db.board_identity_bind("orch", "u-1").await.expect("bind");
        let again = db.board_identity_bind("orch", "u-2").await.expect("rebind");
        assert_eq!(
            (&again.uuid, &again.bound_at),
            (&first.uuid, &first.bound_at),
            "a restarted session keeps its id"
        );
        assert!(again.last_seen >= first.last_seen, "a rebind marks it seen");
        assert_eq!(first.uuid, "u-1");
        db.board_identity_bind("planner", "u-3")
            .await
            .expect("bind");
        let e = db
            .board_identity_bind("orchestrator", "u-4")
            .await
            .expect_err("an alias is not bound");
        assert!(
            matches!(e, SettingsError::InvalidBoardNames { .. }),
            "{e:?}"
        );
        for bad in ["", "Orch", "or ch"] {
            assert!(db.board_identity_bind(bad, "u-5").await.is_err(), "{bad:?}");
        }
        assert!(db.board_identity_bind("x", " ").await.is_err());

        let names = db.board_names().await.expect("names");
        assert_eq!(
            names
                .identities()
                .map(|i| i.name.as_str())
                .collect::<Vec<_>>(),
            ["orch", "planner"]
        );
        assert_eq!(
            names.identity("orchestrator").map(|i| i.uuid.as_str()),
            Some("u-1")
        );
        assert_eq!(
            names.identity("hylla-main").map(|i| i.uuid.as_str()),
            Some("u-1")
        );
        assert_eq!(names.identity("valv"), None);
        assert_eq!(
            names.all_names_of("orchestrator"),
            ["orch", "hylla-main", "orchestrator"]
        );
        assert_eq!(names.all_names_of("planner"), ["planner"]);
        assert_eq!(names.id_of("hylla-main"), Some("u-1"), "through an alias");
    }

    /// A name writes under one id: a bound session's, through any alias of
    /// it, or one kept for a writer that never bound; a writer that later
    /// binds keeps the id it wrote under. Removing a name frees it: the next
    /// writer or session under it gets a new id, even one that wrote before
    /// it bound. A row bound before the time
    /// was kept reads with its bind as its last connection.
    #[tokio::test]
    async fn a_name_writes_under_one_id_until_it_is_removed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_aliases().await.expect("seed");
        db.board_identity_bind("orch", "u-orch")
            .await
            .expect("bind");
        for name in ["orch", "orchestrator", "hylla-main"] {
            assert_eq!(
                db.board_author_id(name, "u-other").await.expect("id"),
                "u-orch",
                "{name}"
            );
        }
        assert_eq!(
            db.board_author_id("developer", "u-dev").await.expect("id"),
            "u-dev"
        );
        assert_eq!(
            db.board_author_id("developer", "u-again")
                .await
                .expect("id"),
            "u-dev",
            "a writer keeps its first id"
        );
        assert!(db.board_author_id("builder", " ").await.is_err());

        db.board_author_id("builder", "u-builder")
            .await
            .expect("writes first");
        let bound = db
            .board_identity_bind("builder", "u-session")
            .await
            .expect("bind");
        assert_eq!(
            bound.uuid, "u-builder",
            "binding keeps the id it wrote under"
        );

        let removed = db
            .board_identity_remove("orchestrator")
            .await
            .expect("remove through an alias");
        assert_eq!(
            (removed.name.as_str(), removed.uuid.as_str()),
            ("orch", "u-orch")
        );
        assert_eq!(db.board_identity("orch").await.expect("read"), None);
        assert_eq!(
            db.board_author_id("orch", "u-new").await.expect("id"),
            "u-new",
            "a removed name moves to a new id"
        );
        assert_eq!(
            db.board_identity_bind("orch", "u-ignored")
                .await
                .expect("bind")
                .uuid,
            "u-new"
        );
        let e = db
            .board_identity_remove("valv")
            .await
            .expect_err("no such session");
        assert!(
            matches!(e, SettingsError::InvalidBoardNames { .. }),
            "{e:?}"
        );

        db.board_identity_remove("builder")
            .await
            .expect("remove a name that wrote before it bound");
        assert_eq!(
            db.board_identity_bind("builder", "u-builder-next")
                .await
                .expect("bind again")
                .uuid,
            "u-builder-next",
            "a removed name that once wrote unbound moves to a new id"
        );

        db.setting_set(
            &identity_key("planner"),
            &serde_json::json!({"uuid": "u-p", "bound_at": "2026-10-01T00:00:00Z"}),
        )
        .await
        .expect("an older row");
        let old = db
            .board_identity("planner")
            .await
            .expect("read")
            .expect("bound");
        assert_eq!(old.last_seen, "2026-10-01T00:00:00Z");
        let seen = db
            .board_identity_bind("planner", "u-x")
            .await
            .expect("rebind");
        assert_eq!(
            (seen.uuid.as_str(), seen.bound_at.as_str()),
            ("u-p", "2026-10-01T00:00:00Z")
        );
        assert!(seen.last_seen > old.last_seen, "{seen:?}");
    }

    /// A row stored behind the setter's back that would be refused reads as
    /// corrupt rather than as a declaration nobody could have meant.
    #[tokio::test]
    async fn a_refused_row_reads_as_corrupt() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn()
            .execute(
                "INSERT INTO settings(key,value,updated_at) VALUES(?1,?2,?3)",
                [
                    crate::db::Value::Text(BOARD_ALIASES_KEY.into()),
                    crate::db::Value::Text(serde_json::json!({"aliases": {"a": "a"}}).to_string()),
                    crate::db::Value::Text(util::now_rfc3339().unwrap()),
                ],
            )
            .await
            .expect("raw corrupted store fixture");
        assert!(matches!(
            db.board_aliases().await,
            Err(SettingsError::CorruptRow(_))
        ));
        db.setting_set(&identity_key("planner"), &serde_json::json!({"uuid": 1}))
            .await
            .expect("raw");
        assert!(matches!(
            db.board_identities().await,
            Err(SettingsError::CorruptRow(_))
        ));
        db.setting_set(&author_key("builder"), &serde_json::json!({"uuid": 1}))
            .await
            .expect("raw");
        assert!(matches!(
            db.board_authors().await,
            Err(SettingsError::CorruptRow(_))
        ));
    }

    /// An id names the bound session that holds it, else the writer no
    /// session binds that writes under it; an id nobody holds names no one.
    #[tokio::test]
    async fn an_id_names_whoever_writes_under_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.board_identity_bind("planner", "u-planner")
            .await
            .expect("bind");
        let dev = db
            .board_author_id("developer", "u-dev")
            .await
            .expect("developer writes");
        let names = db.board_names().await.expect("names");
        assert_eq!(names.name_of_id("u-planner"), Some("planner"));
        assert_eq!(names.name_of_id(&dev), Some("developer"));
        assert_eq!(names.name_of_id("U-DEV"), Some("developer"), "case-blind");
        assert_eq!(names.name_of_id("u-none"), None);
        assert_eq!(names.id_of("planner"), Some("u-planner"));
        assert_eq!(names.id_of("developer"), Some(dev.as_str()));
        assert_eq!(names.id_of("nobody"), None);
        assert!(
            names.identity("developer").is_none(),
            "a writer's id never makes it a bound session"
        );
    }
}
