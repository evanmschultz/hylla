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
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredIdentity {
    uuid: String,
    bound_at: String,
}

/// Every name the board knows, read at one moment: the aliases and the
/// identities they lead to.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct BoardNames {
    aliases: BTreeMap<String, String>,
    identities: BTreeMap<String, BoardIdentity>,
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
        }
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
    /// would then mean two sessions. A refused declaration writes nothing.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardNames`], serialization, timestamp, or
    /// driver failures.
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
        self.setting_set(BOARD_ALIASES_KEY, &serde_json::to_value(aliases)?)
            .await
    }

    /// Records that a session bound `name`, with `uuid` as its id when the
    /// name was never bound before; a name bound again keeps its first id.
    /// Answers the identity as stored.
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
        let fresh = StoredIdentity {
            uuid: uuid.to_owned(),
            bound_at: util::now_rfc3339()?,
        };
        self.setting_create(&identity_key(name), &serde_json::to_value(&fresh)?)
            .await?;
        self.board_identities()
            .await?
            .into_iter()
            .find(|i| i.name == name)
            .ok_or_else(|| {
                SettingsError::CorruptRow(format!(
                    "settings `{}` is gone just after it was written",
                    identity_key(name)
                ))
            })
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
                Some(
                    serde_json::from_value::<StoredIdentity>(entry.value)
                        .map_err(|e| {
                            SettingsError::CorruptRow(format!("settings `{}`: {e}", entry.key))
                        })
                        .map(|stored| BoardIdentity {
                            name,
                            uuid: stored.uuid,
                            bound_at: stored.bound_at,
                        }),
                )
            })
            .collect()
    }

    /// The aliases and identities, read together.
    ///
    /// # Errors
    /// As [`Self::board_aliases`] and [`Self::board_identities`].
    pub async fn board_names(&self) -> Result<BoardNames, SettingsError> {
        Ok(BoardNames::new(
            self.board_aliases().await?,
            self.board_identities().await?,
        ))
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

    /// A name bound twice keeps its first id; a second name gets its own; an
    /// alias cannot be bound; every alias of a name leads to its identity.
    #[tokio::test]
    async fn a_name_keeps_one_id_and_its_aliases_lead_to_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_aliases().await.expect("seed");
        let first = db.board_identity_bind("orch", "u-1").await.expect("bind");
        let again = db.board_identity_bind("orch", "u-2").await.expect("rebind");
        assert_eq!(again, first, "a restarted session keeps its id");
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
    }
}
