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
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::board_claim::{BoardNameClaim, LockSeen, NamesChanging, hold_names_changing};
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

/// The id a writer's row at `key` holds.
///
/// # Errors
/// [`SettingsError::CorruptRow`] for a row that does not parse.
fn author_of(key: &str, value: Json) -> Result<String, SettingsError> {
    let stored: StoredAuthor = serde_json::from_value(value)
        .map_err(|e| SettingsError::CorruptRow(format!("settings `{key}`: {e}")))?;
    Ok(stored.uuid)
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

/// The refusal for a board sessions folder whose path no longer names the
/// folder a change was admitted in, or that could not be opened at all.
fn folder_unknown(dir: &Path, why: &dyn std::fmt::Display) -> SettingsError {
    SettingsError::BoardNameOwnershipUnknown {
        name: format!("every name in {}", dir.display()),
        reason: format!(
            "the board sessions folder {} cannot be trusted: {why}",
            dir.display()
        ),
    }
}

/// Whether `path` is itself a symlink.
fn is_symlink(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink())
}

/// The names agents that are starting, living or lost hold, read in `tx`.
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
    /// transaction that writes the row. The locks are read in the folder the
    /// admission lock opened, and the change is refused unless `sessions`
    /// still names that folder after the reads and again just before the
    /// write; a symlink in its place is refused. A stored row that does not
    /// parse says nothing of what any name meant, so its replacement is
    /// refused while any name at all is held. A refused declaration writes
    /// nothing.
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
        self.board_aliases_set_hooked(sessions, aliases, inside, || {})
            .await
    }

    /// [`Self::board_aliases_set_with`], also running `before_write` inside
    /// the write transaction just before the folder's last check, so a test
    /// can change the folder there.
    async fn board_aliases_set_hooked<F, Fut, W>(
        &self,
        sessions: &Path,
        aliases: &BoardAliases,
        inside: F,
        before_write: W,
    ) -> Result<(), SettingsError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = ()>,
        W: FnOnce() + Send + 'static,
    {
        aliases.check()?;
        let dir = sessions.to_path_buf();
        let joined = tokio::task::spawn_blocking(move || hold_names_changing(&dir)).await;
        let admitted: Arc<NamesChanging> = match joined {
            Ok(Ok(admitted)) => Arc::new(admitted),
            // A symlink in the folder's place is refused for good; any other
            // failure to take the lock is a busy folder, to be tried again.
            Ok(Err(e)) if is_symlink(sessions) => {
                return Err(folder_unknown(sessions, &e));
            }
            Ok(Err(e)) => {
                return Err(SettingsError::BoardNamesBusy {
                    reason: e.to_string(),
                });
            }
            Err(e) => {
                return Err(SettingsError::BoardNamesBusy {
                    reason: format!("the admission lock was not taken: {e}"),
                });
            }
        };
        inside().await;
        let before_row = self.setting_get(BOARD_ALIASES_KEY).await?.map(|e| e.value);
        // A row no reader takes says nothing of what any name meant, so its
        // repair is checked against every name held at all.
        let before = before_row.clone().map(parsed_aliases).transpose();
        let unknown_before = before.is_err();
        let touched = touched_names(&before.unwrap_or_default().unwrap_or_default(), aliases);
        let guard = Arc::clone(&admitted);
        let mut names = touched.clone();
        let seen = tokio::task::spawn_blocking(move || {
            if unknown_before {
                let listed =
                    guard
                        .lock_names()
                        .map_err(|e| SettingsError::BoardNameOwnershipUnknown {
                            name: "every held name".to_owned(),
                            reason: format!("could not list {}: {e}", guard.dir().display()),
                        })?;
                names.extend(listed);
            }
            let seen = names
                .into_iter()
                .map(|name| {
                    let seen = guard.seen(&name);
                    (name, seen)
                })
                .collect::<Vec<_>>();
            guard.check().map_err(|e| folder_unknown(guard.dir(), &e))?;
            Ok::<_, SettingsError>(seen)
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
        let guard = Arc::clone(&admitted);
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
                before_write();
                // The folder could have been swapped since the lock reads, while no lock
                // guarded its path; a row written then would rest on another folder's word.
                guard.check().map_err(|e| folder_unknown(guard.dir(), &e))?;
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
    /// as stored. The aliases and rows are read, and the row written, in one
    /// write transaction, and the answer is what that transaction wrote: a
    /// bind that fails stores nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardNames`] for a name outside the board's
    /// character set, a blank `uuid`, or a name the aliases declare as
    /// another's; [`SettingsError::CorruptRow`] for a row that does not parse;
    /// contention or driver failures otherwise.
    pub async fn board_identity_bind(
        &self,
        name: &str,
        uuid: &str,
    ) -> Result<BoardIdentity, SettingsError> {
        let bound = self
            .board_identity_bind_hooked(name, uuid, (), || Ok(true))
            .await;
        match bound {
            Ok((Some(identity), ())) => Ok(identity),
            Ok((None, ())) => {
                unreachable!("a bind whose check always answers true is never unwanted")
            }
            Err(failed) => Err(failed.error),
        }
    }

    /// [`Self::board_identity_bind`] for a caller that can stop waiting for it,
    /// holding `held` until its write transaction has ended.
    ///
    /// `still_wanted` runs inside the write transaction, once the row is
    /// written and as the last step before the commit; when it answers
    /// `false` the transaction rolls back and the answer is `Ok((None, held))`.
    /// Then nothing is written: a fresh name stays unbound, and a name bound
    /// before keeps its row as it was, its last seen included.
    ///
    /// `held` is moved into the database closure before the transaction
    /// begins, and that closure lets go of it only once the commit or the
    /// rollback has finished. A caller that still awaits gets it back with the
    /// answer, on success, on refusal and on a store error alike. When nobody
    /// awaits any more, the closure still runs to its end on its blocking
    /// thread, and `held` drops there, after the transaction. So a lock or a
    /// folder the caller puts in `held` stands until the identity is committed
    /// or rolled back, whatever becomes of the caller's task.
    ///
    /// # Errors
    /// As [`Self::board_identity_bind`], in a [`HeldBindError`] that carries
    /// `held` back. Its `held` is `None` when the database closure never ran,
    /// or when the store could not end a transaction the closure left open:
    /// `held` has dropped with that error, and nothing is committed.
    pub async fn board_identity_bind_holding<H, C>(
        &self,
        name: &str,
        uuid: &str,
        held: H,
        still_wanted: C,
    ) -> Result<(Option<BoardIdentity>, H), HeldBindError<H>>
    where
        H: Send + 'static,
        C: FnOnce() -> bool + Send + 'static,
    {
        self.board_identity_bind_hooked(name, uuid, held, move || Ok(still_wanted()))
            .await
    }

    /// [`Self::board_identity_bind_holding`] for the start that made `claim`: it binds that
    /// claim's name. Inside the same write transaction, once the row is written, the record the
    /// claim's proof names is read again by its short id and judged by the claim's own rule: the
    /// bind commits only while the proof comes from this store, and the record is starting or
    /// living, holds the proof's name as a spelling of the bound name, and is of the proof's
    /// type. Then `still_wanted` runs, as the last step before the commit. An end, a lost mark
    /// or a removal of the record that landed after the claim read it refuses the bind, and
    /// nothing is written. The check reads in the bind's own transaction, rather than handing
    /// the caller that transaction, so no caller writes in it.
    ///
    /// The claim is the one permission to bind for its start, and this spends it. The claim's
    /// name lock, its proof and `held` move into the database closure before the transaction
    /// begins and stay there until the transaction has ended; the proof drops there. What comes
    /// back is only the name's lock, as a [`BoardNameClaim`], which no bind for a start
    /// takes, and `held`: on success and on refusal. A store error that stops the database
    /// closure gives back neither, and its `held` is `None`. When nobody awaits any more,
    /// both drop in the closure after the transaction, as
    /// [`Self::board_identity_bind_holding`]'s held value does. A refusal made before the
    /// closure runs (a name that is no board name, a blank id, a clock that cannot be read)
    /// drops the proof as well, before any transaction begins.
    ///
    /// What comes back is the guard needed to finish publication, never a second permission:
    ///
    /// ```
    /// use hylla_settings::{BoardNameClaim, OwnStartClaim, SettingsDb};
    ///
    /// async fn once(db: &SettingsDb, claim: OwnStartClaim) -> Option<BoardNameClaim> {
    ///     match db.board_identity_bind_for_start("u-a", claim, (), || true).await {
    ///         Ok((_identity, guard, ())) => Some(guard),
    ///         Err(failed) => failed.held.map(|(guard, ())| guard),
    ///     }
    /// }
    /// ```
    ///
    /// The guard a successful bind gave back cannot be given to a second bind:
    ///
    /// ```compile_fail
    /// use hylla_settings::{OwnStartClaim, SettingsDb};
    ///
    /// async fn again(db: &SettingsDb, claim: OwnStartClaim) {
    ///     let first = db.board_identity_bind_for_start("u-a", claim, (), || true).await;
    ///     if let Ok((_, guard, ())) = first {
    ///         let _ = db.board_identity_bind_for_start("u-b", guard, (), || true).await;
    ///     }
    /// }
    /// ```
    ///
    /// Nor the guard a refused bind gave back:
    ///
    /// ```compile_fail
    /// use hylla_settings::{OwnStartClaim, SettingsDb};
    ///
    /// async fn again(db: &SettingsDb, claim: OwnStartClaim) {
    ///     let first = db.board_identity_bind_for_start("u-a", claim, (), || true).await;
    ///     if let Err(failed) = first {
    ///         if let Some((guard, ())) = failed.held {
    ///             let _ = db.board_identity_bind_for_start("u-b", guard, (), || true).await;
    ///         }
    ///     }
    /// }
    /// ```
    ///
    /// Cooperative: this check stops a mistake, not a hostile program of the same Mac user.
    /// The full fix is card
    /// core-a-trusted-core-process-owns-the-started-agents-board-connection-guard-2026-11-23.
    ///
    /// # Errors
    /// As [`Self::board_identity_bind_holding`], and, in its [`HeldBindError`],
    /// [`SettingsError::StartBindRefused`] naming what the record was found to be. The error's
    /// `held` is the name's lock and `held`, never the claim.
    pub async fn board_identity_bind_for_start<X, C>(
        &self,
        uuid: &str,
        claim: crate::OwnStartClaim,
        held: X,
        still_wanted: C,
    ) -> StartBound<X>
    where
        X: Send + 'static,
        C: FnOnce() -> bool + Send + 'static,
    {
        self.board_identity_bind_for_start_with(uuid, claim, held, still_wanted, |_| Ok(()))
            .await
    }

    /// [`Self::board_identity_bind_for_start`], running `inside` in its write transaction
    /// just before the record is read again, so a test can change the record there.
    pub(crate) async fn board_identity_bind_for_start_with<X, C, S>(
        &self,
        uuid: &str,
        claim: crate::OwnStartClaim,
        held: X,
        still_wanted: C,
        inside: S,
    ) -> StartBound<X>
    where
        X: Send + 'static,
        C: FnOnce() -> bool + Send + 'static,
        S: FnOnce(&Transaction<'_>) -> Result<(), SettingsError> + Send + 'static,
    {
        let (guard, start) = claim.into_parts();
        let name = guard.name().to_owned();
        let short_id = start.short_id().as_str().to_owned();
        let (proof_name, type_id) = (start.name().to_owned(), start.type_id().to_owned());
        let same_store = start.issued_by(self);
        let bound = name.clone();
        let parts = (guard, held, start);
        // The proof is spent: it drops where the transaction has ended, and only the lock and
        // the caller's value come back.
        let keep = |(guard, held, _spent): (_, X, crate::SavedStart)| (guard, held);
        self.board_identity_bind_in(&name, uuid, parts, keep, move |tx| {
            inside(tx)?;
            let found = if same_store {
                let record = crate::agent_records::agent_record_in(tx, &short_id)?;
                let spellings = alias_names_in(tx)?.all_names_of(&bound);
                crate::agent_records::start_refusal(
                    record.as_ref(),
                    &proof_name,
                    &type_id,
                    &spellings,
                )
            } else {
                Some("from another store")
            };
            if let Some(found) = found {
                return Err(SettingsError::StartBindRefused {
                    name: bound,
                    short_id,
                    found,
                });
            }
            Ok(still_wanted())
        })
        .await
        .map(|(identity, (guard, held))| (identity, guard, held))
        .map_err(Box::new)
    }

    /// [`Self::board_identity_bind_holding`], running `before_commit` inside its
    /// write transaction once the row is written: `Ok(false)` rolls back
    /// unwanted, and an error fails the transaction, so a test can fail it
    /// there.
    async fn board_identity_bind_hooked<H, W>(
        &self,
        name: &str,
        uuid: &str,
        held: H,
        before_commit: W,
    ) -> Result<(Option<BoardIdentity>, H), HeldBindError<H>>
    where
        H: Send + 'static,
        W: FnOnce() -> Result<bool, SettingsError> + Send + 'static,
    {
        self.board_identity_bind_in(name, uuid, held, |held| held, move |_| before_commit())
            .await
    }

    /// [`Self::board_identity_bind_hooked`] whose `before_commit` reads in the write
    /// transaction it runs in, and which hands back `keep` of `held`: `keep` runs in the
    /// database closure once the transaction has ended, so what it drops of `held` drops there.
    /// On a refusal made before the closure runs, `keep` runs at once, before any transaction.
    async fn board_identity_bind_in<H, R, K, W>(
        &self,
        name: &str,
        uuid: &str,
        held: H,
        keep: K,
        before_commit: W,
    ) -> Result<(Option<BoardIdentity>, R), HeldBindError<R>>
    where
        H: Send + 'static,
        R: Send + 'static,
        K: FnOnce(H) -> R + Send + 'static,
        W: FnOnce(&Transaction<'_>) -> Result<bool, SettingsError> + Send + 'static,
    {
        if !hylla_config::is_board_name(name) {
            return Err(HeldBindError {
                error: SettingsError::InvalidBoardNames {
                    reason: format!(
                        "{name:?} holds something other than lowercase ASCII letters, digits, '-', '_' and '.'"
                    ),
                },
                held: Some(keep(held)),
            });
        }
        if uuid.trim().is_empty() {
            return Err(HeldBindError {
                error: SettingsError::InvalidBoardNames {
                    reason: format!("{name:?} was bound with a blank id"),
                },
                held: Some(keep(held)),
            });
        }
        let now = match util::now_rfc3339() {
            Ok(now) => now,
            Err(error) => {
                return Err(HeldBindError {
                    error,
                    held: Some(keep(held)),
                });
            }
        };
        let (name, fresh) = (name.to_owned(), uuid.to_owned());
        let ran = self
            .conn()
            .with_conn(move |conn| {
                // `bind_in` ends its transaction, by commit or by rollback, before it
                // returns, so `keep` runs and `held` is let go only after that.
                let answer = bind_in(conn, &name, fresh, now, before_commit);
                Ok::<_, SettingsError>((answer, keep(held)))
            })
            .await;
        match ran {
            Ok((Ok(bound), held)) => Ok((bound, held)),
            Ok((Err(error), held)) => Err(HeldBindError {
                error,
                held: Some(held),
            }),
            Err(error) => Err(HeldBindError { error, held: None }),
        }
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
        let name = name.to_owned();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let names = alias_names_in(&tx)?;
                let current = names.current(&name);
                let key = identity_key(current);
                let value = row_in(&tx, &key)?.ok_or_else(|| SettingsError::InvalidBoardNames {
                    reason: format!("no session on this board is called {name:?}"),
                })?;
                let removed = identity_of(current.to_owned(), &key, value)?;
                let author = author_key(current);
                if let Some(value) = row_in(&tx, &author)? {
                    author_of(&author, value)?;
                }
                tx.execute(
                    "DELETE FROM settings WHERE key IN (?1, ?2)",
                    [Value::Text(key), Value::Text(author)],
                )
                .seal()?;
                commit_with_lock_retry(tx)?;
                Ok(removed)
            })
            .await
    }

    /// Takes the session bound as `name` itself off the board, aliases not followed: its
    /// identity row and the id kept for it as a writer go in one write transaction, so the next
    /// session or writer under the name gets a new id. `still` runs inside that transaction
    /// just before the delete, and the delete is made only when it answers `Ok`: the caller's
    /// proof that the locks it holds are still the ones every reader sees. `still`, and what it
    /// holds, is dropped only once the transaction has ended, so locks it owns stand until the
    /// commit even when the caller's future is dropped meanwhile. Answers what was
    /// removed; `Ok(None)` when no session is bound as `name`. A refusal by `still`, or any
    /// failure, writes nothing.
    ///
    /// # Errors
    /// `Ok(Err(_))` with what `still` refused; [`SettingsError::CorruptRow`] for an identity
    /// row that does not parse; contention or driver failures.
    pub(crate) async fn board_identity_remove_proven<C>(
        &self,
        name: &str,
        still: C,
    ) -> Result<Result<Option<BoardIdentity>, std::io::Error>, SettingsError>
    where
        C: Fn() -> std::io::Result<()> + Send + 'static,
    {
        let name = name.to_owned();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let key = identity_key(&name);
                let Some(value) = row_in(&tx, &key)? else {
                    return Ok(Ok(None));
                };
                let removed = identity_of(name.clone(), &key, value)?;
                if let Err(refused) = still() {
                    return Ok(Err(refused));
                }
                for key in [key, author_key(&name)] {
                    tx.execute("DELETE FROM settings WHERE key = ?1", [Value::Text(key)])
                        .seal()?;
                }
                commit_with_lock_retry(tx)?;
                Ok(Ok(Some(removed)))
            })
            .await
    }

    /// Resolves the name and chooses its id in one transaction. A failed readback or commit
    /// cannot leave a newly created author row behind.
    /// The id `name` writes under: through its alias, the bound session's id,
    /// else the id it wrote under before, else `fresh`, kept from now on, so
    /// every item a name writes carries one id until the name is removed.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardNames`] for a blank `fresh`;
    /// [`SettingsError::CorruptRow`] for a row that does not parse; driver
    /// failures otherwise.
    pub async fn board_author_id(&self, name: &str, fresh: &str) -> Result<String, SettingsError> {
        let (name, fresh) = (name.to_owned(), fresh.to_owned());
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let names = alias_names_in(&tx)?;
                let current = names.current(&name);
                let identity = identity_key(current);
                let key = author_key(current);
                let id = if let Some(value) = row_in(&tx, &identity)? {
                    identity_of(current.to_owned(), &identity, value)?.uuid
                } else if let Some(value) = row_in(&tx, &key)? {
                    author_of(&key, value)?
                } else {
                    if fresh.trim().is_empty() {
                        return Err(SettingsError::InvalidBoardNames {
                            reason: format!("{current:?} was given a blank id"),
                        });
                    }
                    let row = StoredAuthor { uuid: fresh };
                    tx.execute(
                        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)",
                        [
                            Value::Text(key.clone()),
                            Value::Text(serde_json::to_string(&row)?),
                            Value::Text(util::now_rfc3339()?),
                        ],
                    )
                    .seal()?;
                    let stored = row_in(&tx, &key)?.ok_or_else(|| {
                        SettingsError::CorruptRow(format!(
                            "settings `{key}` is gone just after it was written"
                        ))
                    })?;
                    author_of(&key, stored)?
                };
                commit_with_lock_retry(tx)?;
                Ok(id)
            })
            .await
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

/// What a bind for a start answers ([`SettingsDb::board_identity_bind_for_start`]): the
/// identity, `None` when it was unwanted, with the name's lock and the caller's held value; or
/// the failure, boxed since it carries those two back. Never the claim the bind spent.
pub type StartBound<X> =
    Result<(Option<BoardIdentity>, BoardNameClaim, X), Box<HeldBindError<(BoardNameClaim, X)>>>;

/// A bind that failed, and the value it held.
#[derive(Debug)]
pub struct HeldBindError<H> {
    /// Why nothing was bound.
    pub error: SettingsError,
    /// The held value, handed back once the transaction has ended. `None`
    /// when the database closure never ran, or when the store could not end
    /// a transaction the closure left open: the value has dropped with that
    /// error, and nothing is committed.
    pub held: Option<H>,
}

/// Binds `name` in one write transaction on `conn`, and ends that
/// transaction before it returns: committed when `before_commit`, given that
/// transaction to read in, answers `true`, rolled back when it answers `false`
/// (`Ok(None)`) or fails, and rolled back on every other failure.
fn bind_in<W>(
    conn: &rusqlite::Connection,
    name: &str,
    fresh: String,
    now: String,
    before_commit: W,
) -> Result<Option<BoardIdentity>, SettingsError>
where
    W: FnOnce(&Transaction<'_>) -> Result<bool, SettingsError>,
{
    let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
    let names = alias_names_in(&tx)?;
    if let Some(to) = names.aliases().get(name) {
        return Err(SettingsError::InvalidBoardNames {
            reason: format!("{name:?} is an alias of {to:?}; bind {to:?} instead"),
        });
    }
    let key = identity_key(name);
    let identity = match row_in(&tx, &key)? {
        Some(value) => BoardIdentity {
            last_seen: now.clone(),
            ..identity_of(name.to_owned(), &key, value)?
        },
        None => {
            let wrote_as = author_key(name);
            let uuid = match row_in(&tx, &wrote_as)? {
                Some(value) => author_of(&wrote_as, value)?,
                None => fresh,
            };
            BoardIdentity {
                name: name.to_owned(),
                uuid,
                bound_at: now.clone(),
                last_seen: now.clone(),
            }
        }
    };
    let stored = serde_json::to_string(&StoredIdentity {
        uuid: identity.uuid.clone(),
        bound_at: identity.bound_at.clone(),
        last_seen: Some(identity.last_seen.clone()),
    })?;
    tx.execute(
        "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
         ON CONFLICT(key) DO UPDATE SET value = excluded.value, \
         updated_at = excluded.updated_at",
        [Value::Text(key), Value::Text(stored), Value::Text(now)],
    )
    .seal()?;
    // The last step before the commit: nothing the transaction does comes after it.
    if !before_commit(&tx)? {
        return Ok(None);
    }
    commit_with_lock_retry(tx)?;
    Ok(Some(identity))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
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

    #[tokio::test]
    async fn author_readback_failure_rolls_back_new_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.conn().execute_batch("CREATE TRIGGER damage_fixture_author AFTER INSERT ON settings WHEN NEW.key='board.author.fixture' BEGIN UPDATE settings SET value='{}' WHERE key=NEW.key; END;").await.expect("install trigger");
        assert!(db.board_author_id("fixture", "first").await.is_err());
        db.conn()
            .execute_batch("DROP TRIGGER damage_fixture_author")
            .await
            .expect("remove trigger");
        assert_eq!(
            db.board_author_id("fixture", "next").await.expect("retry"),
            "next"
        );
    }

    #[tokio::test]
    async fn removing_a_name_validates_only_its_own_author_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let bound = db
            .board_identity_bind("fixture", "first")
            .await
            .expect("bind");
        let other = db
            .board_identity_bind("other", "second")
            .await
            .expect("bind");
        let key = author_key("fixture");
        let malformed = serde_json::json!({});
        db.setting_set(&key, &malformed)
            .await
            .expect("store fixture");
        let err = db
            .board_identity_remove("fixture")
            .await
            .expect_err("corrupt target");
        assert!(matches!(err, SettingsError::CorruptRow(_)), "{err:?}");
        assert_eq!(
            db.board_identity("fixture").await.expect("read"),
            Some(bound)
        );
        assert_eq!(
            db.setting_get(&key)
                .await
                .expect("read")
                .expect("retained")
                .value,
            malformed
        );
        assert_eq!(
            db.board_identity_remove("other")
                .await
                .expect("unrelated removal"),
            other
        );
    }

    #[tokio::test]
    async fn author_delete_failure_preserves_bound_identity() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.board_author_id("fixture", "first").await.expect("write");
        let bound = db
            .board_identity_bind("fixture", "other")
            .await
            .expect("bind");
        db.conn().execute_batch("CREATE TRIGGER refuse_fixture_delete BEFORE DELETE ON settings WHEN OLD.key='board.author.fixture' BEGIN SELECT RAISE(ABORT, 'fixture refusal'); END;").await.expect("install trigger");
        assert!(db.board_identity_remove("fixture").await.is_err());
        assert_eq!(
            db.board_identity("fixture").await.expect("read"),
            Some(bound)
        );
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

    /// A bind whose write transaction fails after its row is written stores
    /// nothing: a fresh name stays unbound, a name bound before keeps its row
    /// as it was, and a name that wrote before it bound keeps its writer's id
    /// for the next bind. Fails when the bind writes, or reads its answer,
    /// outside the one transaction that can still roll back.
    #[tokio::test]
    async fn a_bind_whose_transaction_fails_stores_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let before = db
            .board_identity_bind("orch", "u-orch")
            .await
            .expect("bind");
        db.board_author_id("builder", "u-builder")
            .await
            .expect("writes first");
        let refuse = || -> Result<bool, SettingsError> {
            Err(SettingsError::InvalidBoardNames {
                reason: "refused inside the bind".to_owned(),
            })
        };
        for name in ["planner", "orch", "builder"] {
            let failed = db
                .board_identity_bind_hooked(name, "u-fresh", (), refuse)
                .await
                .expect_err("refused inside the transaction");
            let e = &failed.error;
            let refused = matches!(e, SettingsError::InvalidBoardNames { reason }
                if reason == "refused inside the bind");
            assert!(refused, "{name}: {e:?}");
            assert_eq!(failed.held, Some(()), "{name}: the held value comes back");
        }
        assert_eq!(db.board_identity("planner").await.expect("read"), None);
        assert_eq!(db.board_identity("builder").await.expect("read"), None);
        assert_eq!(
            db.board_identity("orch").await.expect("read"),
            Some(before),
            "the row bound before is as it was, last seen included"
        );
        assert_eq!(
            db.board_identity_bind("builder", "u-other")
                .await
                .expect("bind")
                .uuid,
            "u-builder",
            "the writer's id is still the one a bind takes"
        );
    }

    /// A bind no longer wanted writes nothing: a fresh name stays unbound, and
    /// a name bound before keeps its row as it was, last seen included. A bind
    /// still wanted binds as `board_identity_bind` does. Fails when the check
    /// runs after the commit, or its refusal reads as a failure.
    #[tokio::test]
    async fn a_bind_no_longer_wanted_writes_nothing() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let before = db
            .board_identity_bind("orch", "u-orch")
            .await
            .expect("bind");
        for name in ["planner", "orch"] {
            assert_eq!(
                db.board_identity_bind_holding(name, "u-fresh", (), || false)
                    .await
                    .expect("refused, not failed"),
                (None, ()),
                "{name}"
            );
        }
        assert_eq!(db.board_identity("planner").await.expect("read"), None);
        assert_eq!(
            db.board_identity("orch").await.expect("read"),
            Some(before.clone()),
            "the row bound before is as it was, last seen included"
        );

        let fresh = db
            .board_identity_bind_holding("planner", "u-planner", (), || true)
            .await
            .expect("bind")
            .0
            .expect("wanted");
        assert_eq!(fresh.uuid, "u-planner");
        assert_eq!(
            db.board_identity("planner").await.expect("read"),
            Some(fresh)
        );
        let again = db
            .board_identity_bind_holding("orch", "u-other", (), || true)
            .await
            .expect("bind")
            .0
            .expect("wanted");
        assert_eq!(
            (again.uuid.as_str(), again.bound_at.as_str()),
            (before.uuid.as_str(), before.bound_at.as_str()),
            "a name bound again keeps its first id"
        );
        assert!(again.last_seen >= before.last_seen, "{again:?}");
        assert_eq!(db.board_identity("orch").await.expect("read"), Some(again));
    }

    /// A start's record that ends, is marked lost or is removed inside the bind's own
    /// transaction, after its claim read it and just before the record is read again, refuses
    /// the bind: the refusal names what was found and ends with the trust words, the name's
    /// lock and the caller's value come back, and no identity is stored. A record that still
    /// holds its name binds, and its lock comes back with the identity. Fails when the bind
    /// reads the record before its transaction begins, or not at all, as
    /// `board_identity_bind_holding` does not, or admits a lost record: that start's identity
    /// is stored.
    #[tokio::test]
    async fn a_starts_record_that_ends_inside_the_bind_stores_nothing() {
        use crate::board_claim::testing::{saved_start, store_with_type};
        use crate::claim_living_own_start;

        let (db, type_id) = store_with_type().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let ended = "UPDATE agent_records SET state = 'ended', holds_name = 0 WHERE short_id = ?1";
        let lost = "UPDATE agent_records SET state = 'lost' WHERE short_id = ?1";
        let removed = "DELETE FROM agent_records WHERE short_id = ?1";
        for (short_id, name, change) in [
            ("aaaaaa", "orch", Some((ended, "ended"))),
            ("bbbbbb", "scout", Some((lost, "lost"))),
            ("cccccc", "critic", Some((removed, "missing"))),
            ("dddddd", "planner", None),
        ] {
            let start = saved_start(&db, &type_id, short_id, name, None).await;
            let claim = claim_living_own_start(&db, dir.path(), name, name, start)
                .await
                .expect("the claim reads a starting record");
            let (id, sql) = (short_id.to_owned(), change.map(|(sql, _)| sql));
            let bound = db
                .board_identity_bind_for_start_with(
                    "u-fresh",
                    claim,
                    (),
                    || true,
                    move |tx| {
                        if let Some(sql) = sql {
                            tx.execute(sql, [Value::Text(id)]).seal()?;
                        }
                        Ok(())
                    },
                )
                .await;
            if let Some((_, want)) = change {
                let failed = bound.expect_err("refused inside the transaction");
                match &failed.error {
                    SettingsError::StartBindRefused {
                        name: refused,
                        short_id: named,
                        found,
                    } => {
                        assert_eq!((refused.as_str(), named.as_str()), (name, short_id));
                        assert_eq!(*found, want, "{name}");
                    }
                    other => panic!("{name}: expected StartBindRefused, got {other:?}"),
                }
                let said = failed.error.to_string();
                assert!(
                    said.ends_with("board-connection-guard-2026-11-23."),
                    "{said}"
                );
                assert!(
                    matches!(&failed.held, Some((guard, ())) if guard.name() == name),
                    "{name}: the name's lock comes back"
                );
                let read = db.board_identity(name).await.expect("read");
                assert_eq!(read, None, "{name}");
            } else {
                let (identity, guard, ()) = bound.expect("bind");
                let identity = identity.expect("wanted");
                assert_eq!((identity.uuid.as_str(), guard.name()), ("u-fresh", name));
                let read = db.board_identity(name).await.expect("read");
                assert_eq!(read, Some(identity), "{name}");
            }
        }
    }

    /// A claim made on one store does not bind on another, though both hold a record with the
    /// same short id, name and type: the bind is refused as from another store, and that store
    /// stores no identity. Fails when the bind does not compare the proof's store: store B
    /// binds the start store A saved.
    #[tokio::test]
    async fn a_start_claimed_on_one_store_does_not_bind_on_another() {
        use crate::board_claim::testing::{
            held_by_record, saved_start, store_with_type, store_with_type_id,
        };
        use crate::claim_living_own_start;

        let (a, type_id) = store_with_type().await;
        let b = store_with_type_id(&type_id).await;
        let dir = tempfile::tempdir().expect("tempdir");
        let start = saved_start(&a, &type_id, "aaaaaa", "orch", None).await;
        held_by_record(&b, &type_id, "aaaaaa", "orch").await;
        let claim = claim_living_own_start(&a, dir.path(), "orch", "orch", start)
            .await
            .expect("store A's own proof");
        let failed = b
            .board_identity_bind_for_start("u-fresh", claim, (), || true)
            .await
            .expect_err("refused: the proof is store A's");
        match &failed.error {
            SettingsError::StartBindRefused { found, .. } => {
                assert_eq!(*found, "from another store");
            }
            other => panic!("expected StartBindRefused, got {other:?}"),
        }
        assert_eq!(b.board_identity("orch").await.expect("read"), None);
    }

    /// After one bind for a start, its record is still starting and holds its name, as it was
    /// when the claim and the bind read it, yet nothing mints a second permission for it: a second
    /// save of the same short id is refused, so no second proof exists, and a serve's claim on
    /// the name is still refused by the record's hold. What the bind gave back cannot itself be
    /// given to a second bind; the `compile_fail` doc tests of
    /// [`SettingsDb::board_identity_bind_for_start`] prove that part. Fails when a save mints
    /// a proof for a short id it gave before, or a bind lets the record's hold go: then a
    /// second bind for the same eligible record could follow.
    #[tokio::test]
    async fn a_bound_start_mints_no_second_proof_and_keeps_its_hold() {
        use crate::board_claim::testing::{new_record, saved_start, store_with_type};
        use crate::{BoardNameClaimError, claim_living_board_name, claim_living_own_start};

        let (db, type_id) = store_with_type().await;
        let dir = tempfile::tempdir().expect("tempdir");
        let start = saved_start(&db, &type_id, "aaaaaa", "orch", None).await;
        let short_id = start.short_id().clone();
        let claim = claim_living_own_start(&db, dir.path(), "orch", "orch", start)
            .await
            .expect("the claim reads a starting record");
        let (identity, guard, ()) = db
            .board_identity_bind_for_start("u-fresh", claim, (), || true)
            .await
            .expect("the first bind");
        assert_eq!(identity.expect("wanted").uuid, "u-fresh");
        assert_eq!(guard.name(), "orch");
        drop(guard);

        let record = db
            .agent_record_get(&short_id)
            .await
            .expect("read")
            .expect("the record stays");
        assert_eq!(
            (record.state, record.holds_name),
            (crate::AgentState::Starting, true),
            "the record is still eligible"
        );
        let again = db
            .agent_record_save_start(&new_record(&type_id, "aaaaaa", "orch", None))
            .await
            .expect_err("a second save of the short id");
        assert!(
            matches!(&again, SettingsError::AgentRecordTaken { field, .. } if *field == "short_id"),
            "{again:?}"
        );
        match claim_living_board_name(&db, dir.path(), "orch", "orch").await {
            Err(BoardNameClaimError::HeldByRecord { short_id: held, .. }) => {
                assert_eq!(held, "aaaaaa");
            }
            other => panic!("expected HeldByRecord, got {other:?}"),
        }
    }

    /// Whether a second connection to the file at `path` can begin a write transaction now,
    /// waiting for no lock. It ends what it began.
    fn can_begin_a_write(path: &camino::Utf8Path) -> bool {
        use rusqlite::ErrorCode::{DatabaseBusy, DatabaseLocked};

        let mut probe =
            rusqlite::Connection::open(path.as_std_path()).expect("a second connection");
        probe
            .busy_timeout(std::time::Duration::ZERO)
            .expect("no lock wait");
        match probe.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate) {
            Ok(tx) => {
                tx.rollback().expect("end the probe's transaction");
                true
            }
            Err(rusqlite::Error::SqliteFailure(code, _))
                if matches!(code.code, DatabaseBusy | DatabaseLocked) =>
            {
                false
            }
            Err(err) => panic!("probe the write lock: {err}"),
        }
    }

    /// Whether the file at `path` stores an identity row for `name`, as a second connection
    /// reads it.
    fn stored(path: &camino::Utf8Path, name: &str) -> bool {
        let reader = rusqlite::Connection::open(path.as_std_path()).expect("a reader");
        let rows: i64 = reader
            .query_row(
                "SELECT count(*) FROM settings WHERE key = ?1",
                [identity_key(name)],
                |row| row.get(0),
            )
            .expect("count the row");
        rows > 0
    }

    /// The still-wanted check runs inside the bind's write transaction: at the check a second
    /// connection to the file cannot begin a write transaction, on the commit side and on the
    /// rollback side. The control is the same probe once the bind has ended: it takes the lock
    /// then, so the refusal at the check is the bind's own transaction. Fails when the check
    /// runs before the write transaction is acquired, or after it has ended.
    #[tokio::test]
    async fn the_still_wanted_check_runs_inside_the_write_transaction() {
        let dir = tempfile::tempdir().expect("dir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open");
        for (name, wanted) in [("planner", true), ("builder", false)] {
            let (at_check_tx, at_check) = std::sync::mpsc::channel();
            let probe = path.clone();
            let (bound, ()) = db
                .board_identity_bind_holding(name, "u-fresh", (), move || {
                    at_check_tx
                        .send(can_begin_a_write(&probe))
                        .expect("the test reads it");
                    wanted
                })
                .await
                .expect("bind");
            assert!(
                !at_check.recv().expect("the check ran"),
                "{name}: at the check the write transaction is held"
            );
            assert_eq!(bound.is_some(), wanted, "{name}");
            assert!(
                can_begin_a_write(&path),
                "{name}: the control: with the bind ended the probe takes the lock"
            );
        }
    }

    /// A held value: on its drop it records whether the write lock was free then and whether
    /// its name's identity was stored, as a second connection sees them.
    #[derive(Debug)]
    struct Witness {
        path: camino::Utf8PathBuf,
        name: &'static str,
        dropped: Arc<AtomicBool>,
        seen: std::sync::mpsc::Sender<(bool, bool)>,
    }

    impl Drop for Witness {
        fn drop(&mut self) {
            self.dropped.store(true, Ordering::SeqCst);
            let seen = (can_begin_a_write(&self.path), stored(&self.path, self.name));
            let _ = self.seen.send(seen);
        }
    }

    /// The held value is alive at the check and drops only after the transaction has ended,
    /// on the commit side and on the rollback side. A caller that awaits gets it back alive. A
    /// caller whose task is aborted while the check runs leaves it in the database closure:
    /// still alive once the task is gone, it drops there with the lock free and the row as
    /// the transaction ended it. Fails when the value drops with the caller's task, or inside
    /// the transaction.
    #[tokio::test]
    async fn the_held_value_drops_only_after_the_transaction_ends() {
        let dir = tempfile::tempdir().expect("dir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8");
        let db = SettingsDb::open(&path).await.expect("open");
        for (name, wanted) in [("planner", true), ("builder", false)] {
            let (seen_tx, seen) = std::sync::mpsc::channel();
            let dropped = Arc::new(AtomicBool::new(false));
            let witness = Witness {
                path: path.clone(),
                name,
                dropped: Arc::clone(&dropped),
                seen: seen_tx,
            };
            let (alive_tx, alive) = std::sync::mpsc::channel();
            let flag = Arc::clone(&dropped);
            let (bound, witness) = db
                .board_identity_bind_holding(name, "u-awaited", witness, move || {
                    alive_tx
                        .send(!flag.load(Ordering::SeqCst))
                        .expect("the test reads it");
                    wanted
                })
                .await
                .expect("bind");
            assert!(
                alive.recv().expect("the check ran"),
                "{name}: alive at the check"
            );
            assert_eq!(bound.is_some(), wanted, "{name}");
            assert!(!dropped.load(Ordering::SeqCst), "{name}: handed back");
            drop(witness);
            assert_eq!(seen.recv().expect("dropped"), (true, wanted), "{name}");
        }
        for (name, wanted) in [("scout", true), ("critic", false)] {
            let (seen_tx, seen) = std::sync::mpsc::channel();
            let dropped = Arc::new(AtomicBool::new(false));
            let witness = Witness {
                path: path.clone(),
                name,
                dropped: Arc::clone(&dropped),
                seen: seen_tx,
            };
            let (reached_tx, reached) = std::sync::mpsc::channel();
            let (go, go_rx) = std::sync::mpsc::channel::<()>();
            let flag = Arc::clone(&dropped);
            let check = move || {
                reached_tx
                    .send(!flag.load(Ordering::SeqCst))
                    .expect("the test waits for the check");
                go_rx.recv().expect("go");
                wanted
            };
            let db_of_caller = db.clone();
            let caller = tokio::spawn(async move {
                db_of_caller
                    .board_identity_bind_holding(name, "u-gone", witness, check)
                    .await
                    .is_ok()
            });
            let alive = tokio::task::spawn_blocking(move || reached.recv())
                .await
                .expect("the waiter")
                .expect("the check is reached");
            assert!(alive, "{name}: alive at the check");
            caller.abort();
            let lost = caller.await.expect_err("the caller's task is aborted");
            assert!(lost.is_cancelled(), "{name}: {lost:?}");
            assert!(
                !dropped.load(Ordering::SeqCst),
                "{name}: the caller's task is gone and the value is still held"
            );
            go.send(()).expect("the check waits for go");
            assert_eq!(
                seen.recv_timeout(std::time::Duration::from_secs(60))
                    .expect("dropped by the database closure"),
                (true, wanted),
                "{name}: dropped with the lock free and the row as the transaction ended it"
            );
            assert_eq!(stored(&path, name), wanted, "{name}");
        }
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

    /// What `name`'s lock in `dir` says now, read under the admission lock.
    fn seen(dir: &Path, name: &str) -> LockSeen {
        hold_names_changing(dir).expect("admission").seen(name)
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
        assert_eq!(seen(dir, serve), LockSeen::Held, "{serve} is still held");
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
        assert_eq!(seen(&dir, "a"), LockSeen::Held);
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
            assert_eq!(seen(&dir, name), LockSeen::Free, "{name}");
        }
    }

    /// The stored aliases row, as it is.
    #[cfg(unix)]
    async fn alias_row(db: &SettingsDb) -> Option<Json> {
        db.setting_get(BOARD_ALIASES_KEY)
            .await
            .expect("read")
            .map(|e| e.value)
    }

    /// The refusal names the board sessions folder and why it is not trusted.
    #[cfg(unix)]
    fn refused_for_the_folder(changed: Result<(), SettingsError>, dir: &Path) {
        match changed {
            Err(SettingsError::BoardNameOwnershipUnknown { name, reason }) => {
                let dir = dir.display().to_string();
                assert!(name.contains(&dir), "{name}");
                assert!(reason.contains(&dir), "{reason}");
            }
            other => panic!("expected BoardNameOwnershipUnknown, got {other:?}"),
        }
    }

    /// A name with no lock file in the admitted folder is free, and the
    /// change lands.
    #[tokio::test]
    async fn a_missing_lock_in_the_admitted_folder_is_free_and_the_change_lands() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let root = tempfile::tempdir().expect("root");
        let dir = root.path().join("sessions");
        drop(serve_holds(&dir, "c"));
        assert!(!dir.join("a.lock").exists() && !dir.join("b.lock").exists());
        assert_eq!(seen(&dir, "a"), LockSeen::Free);
        let wanted = aliases(&[("a", "b")]);
        db.board_aliases_set(&dir, &wanted).await.expect("lands");
        assert_eq!(db.board_aliases().await.expect("read"), wanted);
    }

    /// An admission lock that cannot be taken for a reason other than a
    /// symlink, here a folder where its file belongs, is a busy folder, to be
    /// tried again; nothing is written.
    #[tokio::test]
    async fn an_admission_that_fails_on_io_is_busy() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let root = tempfile::tempdir().expect("root");
        let dir = root.path().join("sessions");
        std::fs::create_dir_all(dir.join("names-changing.gate")).expect("a folder in its place");
        assert!(matches!(
            db.board_aliases_set(&dir, &aliases(&[("a", "b")])).await,
            Err(SettingsError::BoardNamesBusy { .. })
        ));
        assert_eq!(
            db.board_aliases().await.expect("read"),
            BoardAliases::default()
        );
    }

    /// Moves the folder at `dir` to `moved`, and puts an empty folder in its
    /// place when `replace` says so.
    #[cfg(unix)]
    fn swap(dir: &Path, moved: &Path, replace: bool) {
        std::fs::rename(dir, moved).expect("move the folder away");
        if replace {
            std::fs::create_dir(dir).expect("another folder in its place");
        }
    }

    /// A folder swapped for an empty one after the change was admitted, while
    /// a serve holds its lock in the moved one, refuses the change, and the
    /// row stays as it was; the serve still holds its name.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_swapped_after_admission_refuses_the_change() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let root = tempfile::tempdir().expect("root");
        let (dir, moved) = (root.path().join("sessions"), root.path().join("moved"));
        let declared = aliases(&[("x-old", "x-new")]);
        db.board_aliases_set(&dir, &declared)
            .await
            .expect("declared");
        let before = alias_row(&db).await;
        let serve = serve_holds(&dir, "a");
        let inside = {
            let (dir, moved) = (dir.clone(), moved.clone());
            move || async move { swap(&dir, &moved, true) }
        };
        let changed = db
            .board_aliases_set_with(&dir, &aliases(&[("a", "b")]), inside)
            .await;
        refused_for_the_folder(changed, &dir);
        assert_eq!(alias_row(&db).await, before);
        assert_eq!(seen(&moved, "a"), LockSeen::Held);
        drop(serve);
    }

    /// A folder removed after the change was admitted, and not replaced,
    /// refuses the change: its lock files are gone with it, so none of them
    /// says the name is free. The row stays as it was.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_removed_after_admission_refuses_the_change() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let root = tempfile::tempdir().expect("root");
        let dir = root.path().join("sessions");
        let declared = aliases(&[("x-old", "x-new")]);
        db.board_aliases_set(&dir, &declared)
            .await
            .expect("declared");
        let before = alias_row(&db).await;
        let serve = serve_holds(&dir, "a");
        let inside = {
            let dir = dir.clone();
            move || async move { std::fs::remove_dir_all(&dir).expect("remove the folder") }
        };
        let changed = db
            .board_aliases_set_with(&dir, &aliases(&[("a", "b")]), inside)
            .await;
        refused_for_the_folder(changed, &dir);
        assert_eq!(alias_row(&db).await, before);
        drop(serve);
    }

    /// A folder swapped after the lock reads, inside the write transaction,
    /// refuses the change there, and the row stays as it was.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_folder_swapped_before_the_write_refuses_the_change() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let root = tempfile::tempdir().expect("root");
        let (dir, moved) = (root.path().join("sessions"), root.path().join("moved"));
        std::fs::create_dir(&dir).expect("sessions");
        let before = alias_row(&db).await;
        let before_write = {
            let (dir, moved) = (dir.clone(), moved.clone());
            move || swap(&dir, &moved, true)
        };
        let changed = db
            .board_aliases_set_hooked(&dir, &aliases(&[("a", "b")]), || async {}, before_write)
            .await;
        refused_for_the_folder(changed, &dir);
        assert_eq!(alias_row(&db).await, before);
    }

    /// A corrupt row's repair lists the admitted folder's lock files: with the
    /// folder swapped for an empty one after admission, while a serve holds a
    /// name in the moved one, the repair is refused and the row stays.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_corrupt_rows_repair_with_a_swapped_folder_is_refused() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let root = tempfile::tempdir().expect("root");
        let (dir, moved) = (root.path().join("sessions"), root.path().join("moved"));
        let corrupt = serde_json::json!({"aliases": 42});
        db.setting_set(BOARD_ALIASES_KEY, &corrupt)
            .await
            .expect("raw");
        let serve = serve_holds(&dir, "x");
        let inside = {
            let (dir, moved) = (dir.clone(), moved.clone());
            move || async move { swap(&dir, &moved, true) }
        };
        let changed = db
            .board_aliases_set_with(&dir, &aliases(&[("a", "b")]), inside)
            .await;
        refused_for_the_folder(changed, &dir);
        assert_eq!(alias_row(&db).await, Some(corrupt));
        drop(serve);
    }

    /// A symlink in the folder's place is refused, whether it stood there
    /// before the change or was put there after admission, even one leading
    /// to the very folder that was opened. The row stays as it was.
    #[cfg(unix)]
    #[tokio::test]
    async fn a_symlink_in_the_folders_place_refuses_the_change() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let root = tempfile::tempdir().expect("root");
        let real = root.path().join("real");
        std::fs::create_dir(&real).expect("real");
        let link = root.path().join("linked");
        std::os::unix::fs::symlink(&real, &link).expect("symlink");
        let wanted = aliases(&[("a", "b")]);
        refused_for_the_folder(db.board_aliases_set(&link, &wanted).await, &link);
        assert_eq!(alias_row(&db).await, None);

        let (dir, moved) = (root.path().join("sessions"), root.path().join("moved"));
        std::fs::create_dir(&dir).expect("sessions");
        let inside = {
            let (dir, moved) = (dir.clone(), moved.clone());
            move || async move {
                swap(&dir, &moved, false);
                std::os::unix::fs::symlink(&moved, &dir).expect("symlink to the opened folder");
            }
        };
        refused_for_the_folder(db.board_aliases_set_with(&dir, &wanted, inside).await, &dir);
        assert_eq!(alias_row(&db).await, None);
    }
}
