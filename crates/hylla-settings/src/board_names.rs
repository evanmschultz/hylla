//! Who is on the board, by name: each session that has bound a
//! `--board-channel` is one identity with its own UUID, and an alias is an
//! older name that means that identity.
//!
//! The aliases are one declared `settings` row ([`BOARD_ALIASES_KEY`]),
//! shipped as seeded, editable data (`seed/board_aliases.json`), never a
//! compiled name. Each identity is its own row under
//! [`BOARD_IDENTITY_KEY_PREFIX`], so two sessions binding at once never
//! overwrite each other, and a name bound again keeps its first UUID.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::board_claim::{LockSeen, hold_names_changing, lock_names, lock_seen};
use crate::db::{Query as _, Transaction, TransactionBehavior, Value};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry};
use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{BOARD_QUEUE_KEY, BoardQueue, SealDriverError, SettingsDb, SettingsError};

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

/// The stored aliases row as a declaration.
///
/// # Errors
/// [`SettingsError::CorruptRow`] for a row that does not parse or that
/// [`BoardAliases::check`] refuses.
fn parsed_aliases(value: Json) -> Result<BoardAliases, SettingsError> {
    let corrupt = |e: &dyn std::fmt::Display| {
        SettingsError::CorruptRow(format!("settings `{BOARD_ALIASES_KEY}`: {e}"))
    };
    let declared: BoardAliases = serde_json::from_value(value).map_err(|e| corrupt(&e))?;
    declared.check().map_err(|e| corrupt(&e))?;
    Ok(declared)
}

/// Every name whose meaning changes from `old` to `new`: each alias added,
/// removed or retargeted, the names it stood for and stands for, and every
/// other name of those sessions, under either map.
fn touched_names(old: &BoardAliases, new: &BoardAliases) -> BTreeSet<String> {
    let maps = [
        BoardNames::new(old.clone(), Vec::new()),
        BoardNames::new(new.clone(), Vec::new()),
    ];
    let mut touched = BTreeSet::new();
    let keys: BTreeSet<&String> = old.aliases.keys().chain(new.aliases.keys()).collect();
    for key in keys {
        let (was, is) = (old.aliases.get(key), new.aliases.get(key));
        if was == is {
            continue;
        }
        for name in [Some(key), was, is].into_iter().flatten() {
            for map in &maps {
                touched.extend(map.all_names_of(name));
            }
        }
    }
    touched
}

/// The stored value of `key`, read in `tx`; `None` when the row is absent.
fn row_in(tx: &Transaction, key: &str) -> Result<Option<Json>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT value FROM settings WHERE key = ?1",
            [Value::Text(key.to_owned())],
        )
        .seal()?;
    rows.next()
        .map(|row| -> Result<Json, SettingsError> {
            Ok(serde_json::from_str(&row.get::<String>(0).seal()?)?)
        })
        .transpose()
}

/// The board's names as the stored aliases row says them, read in `tx`; no alias when the row
/// is absent. It knows no identity: what a spelling means needs only the aliases.
///
/// # Errors
/// [`SettingsError::CorruptRow`] as [`SettingsDb::board_aliases`] refuses the row; driver
/// failures.
pub(crate) fn alias_names_in(tx: &Transaction) -> Result<BoardNames, SettingsError> {
    let aliases = row_in(tx, BOARD_ALIASES_KEY)?
        .map(parsed_aliases)
        .transpose()?
        .unwrap_or_default();
    Ok(BoardNames::new(aliases, Vec::new()))
}

/// The names of every bound identity, read in `tx`.
fn identity_names_in(tx: &Transaction) -> Result<Vec<String>, SettingsError> {
    tx.query(
        "SELECT key FROM settings WHERE substr(key, 1, length(?1)) = ?1",
        [Value::Text(BOARD_IDENTITY_KEY_PREFIX.to_owned())],
    )
    .seal()?
    .map(|row| -> Result<String, SettingsError> {
        let key: String = row.get(0).seal()?;
        Ok(key
            .strip_prefix(BOARD_IDENTITY_KEY_PREFIX)
            .unwrap_or(&key)
            .to_owned())
    })
    .collect()
}

/// The declared queue, read in `tx`; `None` when the row is absent.
///
/// # Errors
/// [`SettingsError::CorruptRow`] as [`SettingsDb::board_queue`] refuses it.
fn queue_in(tx: &Transaction) -> Result<Option<BoardQueue>, SettingsError> {
    let Some(value) = row_in(tx, BOARD_QUEUE_KEY)? else {
        return Ok(None);
    };
    let corrupt = |e: &dyn std::fmt::Display| {
        SettingsError::CorruptRow(format!("settings `{BOARD_QUEUE_KEY}`: {e}"))
    };
    let declared: BoardQueue = serde_json::from_value(value).map_err(|e| corrupt(&e))?;
    declared.check().map_err(|e| corrupt(&e))?;
    Ok(Some(declared))
}

/// The names agents that are starting or living hold, read in `tx`.
fn held_names_in(tx: &Transaction) -> Result<BTreeSet<String>, SettingsError> {
    tx.query("SELECT name FROM agent_records WHERE holds_name = 1", ())
        .seal()?
        .map(|row| row.get::<String>(0).seal())
        .collect()
}

impl SettingsDb {
    /// Writes the shipped aliases unless they were seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_aliases(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_aliases()?)?;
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
        parsed_aliases(entry.value)
    }

    /// Declares the aliases, replacing any earlier declaration. An alias that
    /// is already a bound identity's own name is refused, since that name
    /// would then mean two sessions. So is one making the declared queue's
    /// holder and writer one name, which [`BoardQueue::check`](crate::BoardQueue::check)
    /// cannot see, and one touching the name the queue writes as.
    ///
    /// A change that alters what a held name means is refused too: every
    /// name of an alias added, removed or retargeted, under the old map and
    /// the new, is checked against the agent records that hold names and
    /// against the serves' locks in `sessions`, the board sessions folder. It
    /// holds the admission lock there from before that check until its
    /// commit, so no serve binds in between, and it reads the records in the
    /// transaction that writes the row. A stored row that does not parse says
    /// nothing of what any name meant, so its replacement is refused while
    /// any name at all is held. A refused declaration writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardNames`],
    /// [`SettingsError::InvalidBoardQueue`], [`SettingsError::BoardNameHeld`],
    /// [`SettingsError::BoardNameOwnershipUnknown`],
    /// [`SettingsError::BoardNamesBusy`], a corrupt queue row,
    /// serialization, timestamp, or driver failures.
    pub async fn board_aliases_set(
        &self,
        sessions: &Path,
        aliases: &BoardAliases,
    ) -> Result<(), SettingsError> {
        self.board_aliases_set_with(sessions, aliases, || async {})
            .await
    }

    /// [`Self::board_aliases_set`], running `inside` once the admission lock
    /// is held and before anything is read, so a test can hold a change there.
    async fn board_aliases_set_with<F, Fut>(
        &self,
        sessions: &Path,
        aliases: &BoardAliases,
        inside: F,
    ) -> Result<(), SettingsError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = ()>,
    {
        aliases.check()?;
        let dir = sessions.to_path_buf();
        let admitted = tokio::task::spawn_blocking(move || hold_names_changing(&dir))
            .await
            .map_err(|e| SettingsError::BoardNamesBusy {
                reason: format!("the admission lock was not taken: {e}"),
            })?
            .map_err(|e| SettingsError::BoardNamesBusy {
                reason: e.to_string(),
            })?;
        inside().await;
        let before_row = self.setting_get(BOARD_ALIASES_KEY).await?.map(|e| e.value);
        // A row no reader takes says nothing of what any name meant, so its
        // repair is checked against every name held at all.
        let before = before_row.clone().map(parsed_aliases).transpose();
        let unknown_before = before.is_err();
        let touched = touched_names(&before.unwrap_or_default().unwrap_or_default(), aliases);
        let dir = sessions.to_path_buf();
        let mut names = touched.clone();
        let seen = tokio::task::spawn_blocking(move || {
            if unknown_before {
                let listed =
                    lock_names(&dir).map_err(|e| SettingsError::BoardNameOwnershipUnknown {
                        name: "every held name".to_owned(),
                        reason: format!("could not list {}: {e}", dir.display()),
                    })?;
                names.extend(listed);
            }
            Ok::<_, SettingsError>(
                names
                    .into_iter()
                    .map(|name| {
                        let seen = lock_seen(&dir, &name);
                        (name, seen)
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .await
        .map_err(|e| SettingsError::BoardNamesBusy {
            reason: format!("the name locks were not read: {e}"),
        })??;
        for (name, seen) in seen {
            match seen {
                LockSeen::Free => {}
                LockSeen::Held => {
                    return Err(SettingsError::BoardNameHeld {
                        name,
                        by: "a running hylla serve",
                    });
                }
                LockSeen::Unknown(reason) => {
                    return Err(SettingsError::BoardNameOwnershipUnknown { name, reason });
                }
            }
        }
        let proposed = aliases.clone();
        let value = serde_json::to_string(aliases)?;
        let now = util::now_rfc3339()?;
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if row_in(&tx, BOARD_ALIASES_KEY)? != before_row {
                    return Err(SettingsError::BoardNamesBusy {
                        reason: "the aliases changed while this change was checked".to_owned(),
                    });
                }
                for name in identity_names_in(&tx)? {
                    if let Some(to) = proposed.aliases.get(&name) {
                        return Err(SettingsError::InvalidBoardNames {
                            reason: format!(
                                "{name:?} is a bound session's own name, so it cannot also mean \
                                 {to:?}"
                            ),
                        });
                    }
                }
                if let Some(queue) = queue_in(&tx)? {
                    // A holder and writer that differ as text become one name only
                    // through an alias with the writer on one side, which this refuses.
                    queue.check_aliases(&proposed)?;
                }
                let held = held_names_in(&tx)?;
                let hit = if unknown_before {
                    held.into_iter().next()
                } else {
                    touched.into_iter().find(|name| held.contains(name))
                };
                if let Some(name) = hit {
                    return Err(SettingsError::BoardNameHeld {
                        name,
                        by: "an agent Hylla started",
                    });
                }
                tx.execute(
                    "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
                     ON CONFLICT(key) DO UPDATE SET value = excluded.value, \
                     updated_at = excluded.updated_at",
                    [
                        Value::Text(BOARD_ALIASES_KEY.to_owned()),
                        Value::Text(value),
                        Value::Text(now),
                    ],
                )
                .seal()?;
                commit_with_lock_retry(tx)
            })
            .await?;
        drop(admitted);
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
    /// every item a name writes carries one id until the name is removed.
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
    use std::sync::Arc;
    use tokio::sync::Mutex;

    fn aliases(pairs: &[(&str, &str)]) -> BoardAliases {
        BoardAliases {
            aliases: pairs
                .iter()
                .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                .collect(),
        }
    }

    /// The shipped aliases land once; a later seed keeps the user's edit.
    #[tokio::test]
    async fn the_seed_declares_the_shipped_aliases_once() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sessions = tempfile::tempdir().expect("sessions");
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
        db.board_aliases_set(sessions.path(), &edited)
            .await
            .expect("edit");
        db.seed_default_board_aliases().await.expect("reseed");
        assert_eq!(db.board_aliases().await.expect("read"), edited);
    }

    /// A self-alias, an alias of an alias, a name outside the set, and an
    /// alias taking a bound session's own name are each refused, and the
    /// declaration stays as it was.
    #[tokio::test]
    async fn an_alias_that_would_make_a_name_mean_two_things_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sessions = tempfile::tempdir().expect("sessions");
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
            let e = db
                .board_aliases_set(sessions.path(), &bad)
                .await
                .expect_err("refused");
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
        let sessions = tempfile::tempdir().expect("sessions");
        db.seed_default_board_aliases().await.expect("seed aliases");
        db.seed_default_board_queue().await.expect("seed queue");
        let before = db.board_aliases().await.expect("read");
        for bad in [aliases(&[("queue", "orch")]), aliases(&[("orch", "queue")])] {
            let e = db
                .board_aliases_set(sessions.path(), &bad)
                .await
                .expect_err("refused");
            assert!(
                matches!(e, SettingsError::InvalidBoardQueue { .. }),
                "{bad:?}: {e:?}"
            );
            assert_eq!(db.board_aliases().await.expect("read"), before, "{bad:?}");
        }
        let fine = aliases(&[("b-old", "b-new")]);
        db.board_aliases_set(sessions.path(), &fine)
            .await
            .expect("the control");
        assert_eq!(db.board_aliases().await.expect("read"), fine);
    }

    /// An alias making a session mean the queue's writer would leave that session
    /// deaf to its own work, and aliasing the writer away would lose its name, so
    /// each is refused and the declaration stays as it was. An unrelated alias lands.
    #[tokio::test]
    async fn an_alias_touching_the_queues_writer_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sessions = tempfile::tempdir().expect("sessions");
        db.seed_default_board_queue().await.expect("seed queue");
        let before = db.board_aliases().await.expect("read");
        for (alias, name) in [("b-old", "queue"), ("queue", "b-new")] {
            let bad = aliases(&[(alias, name)]);
            let e = db
                .board_aliases_set(sessions.path(), &bad)
                .await
                .expect_err("refused");
            assert!(
                matches!(e, SettingsError::InvalidBoardQueue { .. }),
                "{bad:?}: {e:?}"
            );
            let said = e.to_string();
            assert!(said.contains(&format!("{alias:?} of {name:?}")), "{said}");
            assert_eq!(db.board_aliases().await.expect("read"), before, "{bad:?}");
        }
        let fine = aliases(&[("b-old", "b-new")]);
        db.board_aliases_set(sessions.path(), &fine)
            .await
            .expect("the control");
        assert_eq!(db.board_aliases().await.expect("read"), fine);
    }

    /// With no queue declared the writer has no name yet, so the alias lands.
    #[tokio::test]
    async fn an_alias_of_the_shipped_writer_with_no_queue_declared_lands() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sessions = tempfile::tempdir().expect("sessions");
        let edited = aliases(&[("b-old", "queue")]);
        db.board_aliases_set(sessions.path(), &edited)
            .await
            .expect("lands");
        assert_eq!(db.board_aliases().await.expect("read"), edited);
    }

    /// With no queue declared there is nothing to collapse, so the alias lands.
    #[tokio::test]
    async fn an_alias_with_no_queue_declared_has_nothing_to_collapse() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sessions = tempfile::tempdir().expect("sessions");
        let edited = aliases(&[("queue", "orch")]);
        db.board_aliases_set(sessions.path(), &edited)
            .await
            .expect("lands");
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
        db.setting_set(
            BOARD_ALIASES_KEY,
            &serde_json::json!({"aliases": {"a": "a"}}),
        )
        .await
        .expect("raw");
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

    /// The serve's lock on `name` in `dir`, held.
    fn serve_holds(dir: &Path, name: &str) -> crate::BoardNameClaim {
        crate::claim_board_name(dir, name).expect("a serve holds it")
    }

    /// The holders are as they were: the record still holds its name, and
    /// the serve's lock is still held.
    async fn holders_unchanged(db: &SettingsDb, dir: &Path, record: &str, serve: &str) {
        assert!(
            db.agent_record_holding_name(record)
                .await
                .expect("read")
                .is_some(),
            "the record still holds {record}"
        );
        assert_eq!(
            lock_seen(dir, serve),
            LockSeen::Held,
            "{serve} is still held"
        );
    }

    /// With a record holding one name and a serve holding another, an alias
    /// joining the two is refused whichever side holds which, as is one that
    /// changes either alone, and the map and both holders stay as they were.
    /// An unrelated alias lands.
    #[tokio::test]
    async fn an_alias_joining_two_held_names_is_refused_either_way() {
        let (db, type_id) = crate::board_claim::testing::store_with_type().await;
        let sessions = tempfile::tempdir().expect("sessions");
        let dir = sessions.path();
        crate::board_claim::testing::held_by_record(&db, &type_id, "aaaaaa", "a").await;
        crate::board_claim::testing::held_by_record(&db, &type_id, "bbbbbb", "d").await;
        let _b = serve_holds(dir, "b");
        let _c = serve_holds(dir, "c");
        for (bad, record, serve) in [
            (aliases(&[("a", "b")]), "a", "b"),
            (aliases(&[("c", "d")]), "d", "c"),
            (aliases(&[("a", "z")]), "a", "b"),
            (aliases(&[("y", "c")]), "d", "c"),
        ] {
            let e = db.board_aliases_set(dir, &bad).await.expect_err("refused");
            assert!(
                matches!(e, SettingsError::BoardNameHeld { .. }),
                "{bad:?}: {e:?}"
            );
            assert_eq!(
                db.board_aliases().await.expect("read"),
                BoardAliases::default()
            );
            holders_unchanged(&db, dir, record, serve).await;
        }
        let fine = aliases(&[("e-old", "e-new")]);
        db.board_aliases_set(dir, &fine)
            .await
            .expect("an unrelated alias lands while both live");
        assert_eq!(db.board_aliases().await.expect("read"), fine);
        holders_unchanged(&db, dir, "a", "b").await;
    }

    /// An alias removed or retargeted while a serve or a record holds a
    /// spelling of its session is refused, and the map stays as it was.
    #[tokio::test]
    async fn an_alias_under_a_held_spelling_is_neither_removed_nor_retargeted() {
        let (db, type_id) = crate::board_claim::testing::store_with_type().await;
        let sessions = tempfile::tempdir().expect("sessions");
        let dir = sessions.path();
        let declared = aliases(&[("b-old", "b-new"), ("r-old", "r-new")]);
        db.board_aliases_set(dir, &declared)
            .await
            .expect("aliases while nothing is held");
        let _held = serve_holds(dir, "b-new");
        crate::board_claim::testing::held_by_record(&db, &type_id, "aaaaaa", "r-old").await;
        for bad in [
            aliases(&[("r-old", "r-new")]),
            aliases(&[("b-old", "c"), ("r-old", "r-new")]),
            aliases(&[("b-old", "b-new")]),
            aliases(&[("b-old", "b-new"), ("r-old", "c")]),
        ] {
            let e = db.board_aliases_set(dir, &bad).await.expect_err("refused");
            assert!(
                matches!(e, SettingsError::BoardNameHeld { .. }),
                "{bad:?}: {e:?}"
            );
            assert_eq!(db.board_aliases().await.expect("read"), declared, "{bad:?}");
        }
    }

    /// A lock that cannot be read is not proven free, so the change is
    /// refused naming it, and the map stays as it was.
    #[tokio::test]
    async fn an_unreadable_lock_refuses_the_change() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sessions = tempfile::tempdir().expect("sessions");
        std::fs::create_dir(sessions.path().join("x.lock")).expect("a folder where a file goes");
        let e = db
            .board_aliases_set(sessions.path(), &aliases(&[("x", "y")]))
            .await
            .expect_err("refused");
        match e {
            SettingsError::BoardNameOwnershipUnknown { name, .. } => assert_eq!(name, "x"),
            other => panic!("expected BoardNameOwnershipUnknown, got {other:?}"),
        }
        assert_eq!(
            db.board_aliases().await.expect("read"),
            BoardAliases::default()
        );
    }

    /// While the board's names are being changed for the whole wait, a change
    /// is refused by name and writes nothing; once they are not, it lands.
    #[tokio::test]
    async fn a_change_that_waits_out_its_bound_is_refused_by_name() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sessions = tempfile::tempdir().expect("sessions");
        let changing = hold_names_changing(sessions.path()).expect("admission");
        let wanted = aliases(&[("a", "b")]);
        let e = db
            .board_aliases_set(sessions.path(), &wanted)
            .await
            .expect_err("refused");
        match &e {
            SettingsError::BoardNamesBusy { reason } => {
                assert!(reason.contains("names-changing"), "{reason}");
            }
            other => panic!("expected BoardNamesBusy, got {other:?}"),
        }
        assert_eq!(
            db.board_aliases().await.expect("read"),
            BoardAliases::default()
        );
        drop(changing);
        db.board_aliases_set(sessions.path(), &wanted)
            .await
            .expect("lands once the names are not changing");
    }

    /// A row no reader takes says nothing of what any name meant: its repair
    /// is refused while a serve or a record holds any name at all, even one
    /// the new map does not name, and lands once nothing is held.
    #[tokio::test]
    async fn a_corrupt_row_is_repaired_only_while_no_name_is_held() {
        let (db, type_id) = crate::board_claim::testing::store_with_type().await;
        let sessions = tempfile::tempdir().expect("sessions");
        let dir = sessions.path();
        // Saved first: a record save reads the aliases, and refuses a row it cannot read.
        let record =
            crate::board_claim::testing::held_by_record(&db, &type_id, "aaaaaa", "y").await;
        let corrupt = serde_json::json!({"aliases": 42});
        db.setting_set(BOARD_ALIASES_KEY, &corrupt)
            .await
            .expect("raw");
        let fine = aliases(&[("a", "b")]);
        let serve = serve_holds(dir, "x");
        match db.board_aliases_set(dir, &fine).await {
            Err(SettingsError::BoardNameHeld { name, .. }) => assert_eq!(name, "x"),
            other => panic!("expected BoardNameHeld for x, got {other:?}"),
        }
        let row = db.setting_get(BOARD_ALIASES_KEY).await.expect("read");
        assert_eq!(row.map(|e| e.value), Some(corrupt.clone()));
        drop(serve);
        match db.board_aliases_set(dir, &fine).await {
            Err(SettingsError::BoardNameHeld { name, .. }) => assert_eq!(name, "y"),
            other => panic!("expected BoardNameHeld for y, got {other:?}"),
        }
        let row = db.setting_get(BOARD_ALIASES_KEY).await.expect("read");
        assert_eq!(row.map(|e| e.value), Some(corrupt));
        crate::board_claim::testing::end(&db, &record).await;
        db.board_aliases_set(dir, &fine)
            .await
            .expect("repaired once nothing is held");
        assert_eq!(db.board_aliases().await.expect("read"), fine);
    }

    /// A change made while a serve is inside its bind, both its locks held,
    /// is refused by name for want of the admission lock and writes nothing;
    /// the serve binds. Made once the serve is bound, the same change is
    /// refused by the serve's name lock.
    #[tokio::test]
    async fn a_change_made_inside_a_serves_bind_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sessions = tempfile::tempdir().expect("sessions");
        let dir = sessions.path().to_path_buf();
        let wanted = aliases(&[("a", "b")]);
        let during: Arc<Mutex<Option<Result<(), SettingsError>>>> = Arc::default();
        let inside = {
            let (db, dir, wanted) = (db.clone(), dir.clone(), wanted.clone());
            let during = Arc::clone(&during);
            move || async move {
                let changed = db.board_aliases_set(&dir, &wanted).await;
                *during.lock().await = Some(changed);
            }
        };
        let claim = crate::board_claim::claim_living_with(&db, &dir, "a", "a", || async {}, inside)
            .await
            .expect("the serve binds");
        match during
            .lock()
            .await
            .take()
            .expect("the change ran inside the bind")
        {
            Err(SettingsError::BoardNamesBusy { reason }) => {
                assert!(reason.contains("names-changing"), "{reason}");
            }
            other => panic!("expected BoardNamesBusy, got {other:?}"),
        }
        assert_eq!(
            db.board_aliases().await.expect("read"),
            BoardAliases::default()
        );
        match db.board_aliases_set(&dir, &wanted).await {
            Err(SettingsError::BoardNameHeld { name, .. }) => assert_eq!(name, "a"),
            other => panic!("expected BoardNameHeld, got {other:?}"),
        }
        assert_eq!(
            db.board_aliases().await.expect("read"),
            BoardAliases::default()
        );
        assert_eq!(claim.name(), "a");
        assert_eq!(lock_seen(&dir, "a"), LockSeen::Held);
    }

    /// A serve that binds while a change is inside its check is refused by
    /// name for want of the admission lock and holds nothing; the change
    /// lands. Bound after the change, a serve that read the name before it
    /// is refused, since the name means another session now.
    #[tokio::test]
    async fn a_serve_binding_inside_a_change_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let sessions = tempfile::tempdir().expect("sessions");
        let dir = sessions.path().to_path_buf();
        let resolved = db
            .board_names()
            .await
            .expect("names")
            .current("a")
            .to_owned();
        let wanted = aliases(&[("a", "b")]);
        type Bound = Result<crate::BoardNameClaim, crate::BoardNameClaimError>;
        let during: Arc<Mutex<Option<Bound>>> = Arc::default();
        let inside = {
            let (db, dir, resolved) = (db.clone(), dir.clone(), resolved.clone());
            let during = Arc::clone(&during);
            move || async move {
                let bound = crate::claim_living_board_name(&db, &dir, "a", &resolved).await;
                *during.lock().await = Some(bound);
            }
        };
        db.board_aliases_set_with(&dir, &wanted, inside)
            .await
            .expect("the change lands");
        match during
            .lock()
            .await
            .take()
            .expect("the serve ran inside the change")
        {
            Err(crate::BoardNameClaimError::NamesChanging { path }) => {
                assert_eq!(
                    path.file_name(),
                    Some(std::ffi::OsStr::new("names-changing.gate"))
                );
            }
            other => panic!("expected NamesChanging, got {other:?}"),
        }
        assert_eq!(db.board_aliases().await.expect("read"), wanted);
        match crate::claim_living_board_name(&db, &dir, "a", &resolved).await {
            Err(crate::BoardNameClaimError::IdentityChanged { given, was, now }) => {
                assert_eq!(
                    (given.as_str(), was.as_str(), now.as_str()),
                    ("a", "a", "b")
                );
            }
            other => panic!("expected IdentityChanged, got {other:?}"),
        }
        for name in ["a", "b"] {
            assert_eq!(lock_seen(&dir, name), LockSeen::Free, "{name}");
        }
    }
}
