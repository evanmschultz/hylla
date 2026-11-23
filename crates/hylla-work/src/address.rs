//! Who a board write reaches: the names picked for it, each turned into the
//! one current name it means. Nothing is read out of the text: an `@` the
//! writer typed is plain text, so an email address or an unpicked name never
//! adds a recipient or refuses a write.
//!
//! A picked name nobody on the board has is refused, never sent silently;
//! the caller keeps the writer's text.
//!
//! A known name nobody holds now is not refused: the item is kept by name for
//! the next agent that takes it, and [`crate::not_held`] names it so the
//! sender is told. A failed read of who holds a name never refuses a write.

use std::path::Path;

use hylla_settings::{BoardNames, SettingsDb, SettingsError};

use crate::DEVELOPER;
use crate::queue_holder::{HolderObservation, HolderUnknown, observe_session_holder};

/// What a sender is told beside the names [`crate::Unheld::Names`] holds.
pub const NOT_HELD_NOTE: &str =
    "nobody holds this name now; it is kept for the next agent that takes it";

/// What a sender is told when [`crate::Unheld::NotRead`] is the answer.
pub const NOT_READ_NOTE: &str =
    "Hylla could not check who holds these names now; the message is stored";

/// Why the names a write is addressed to were refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    /// No session or person on the board has these names: every one, so the
    /// writer fixes them all at once.
    #[error("no session or person on this board is called {}", names.join(", "))]
    Unknown {
        /// Each name as given, in the order picked.
        names: Vec<String>,
    },
    /// Picked twice, or picked under two names of one identity.
    #[error("recipient {name:?} is picked more than once")]
    Repeated {
        /// The name picked again.
        name: String,
    },
    /// The writer picked themself.
    #[error("recipient {name:?} is the one writing it")]
    ToSelf {
        /// The name as given.
        name: String,
    },
}

/// The current names a write by `writer` goes to: each of `picked`, as the
/// name it currently means.
///
/// Known means a bound session ([`BoardNames::identity`]), or one of
/// `others` (people, declared defaults, the card's writers), through its
/// aliases either way.
///
/// # Errors
/// [`AddressError::Repeated`] or [`AddressError::ToSelf`] for the first such
/// pick; else [`AddressError::Unknown`] naming every unknown name.
pub fn address(
    names: &BoardNames,
    others: &[String],
    writer: &str,
    picked: &[String],
) -> Result<Vec<String>, AddressError> {
    let me = names.current(writer);
    let known = |current: &str| {
        names.identity(current).is_some() || others.iter().any(|o| names.current(o) == current)
    };
    let mut to: Vec<String> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    for (i, name) in picked.iter().enumerate() {
        let current = names.current(name);
        if picked[..i].contains(name) || to.iter().any(|t| t == current) {
            return Err(AddressError::Repeated { name: name.clone() });
        }
        if current == me {
            return Err(AddressError::ToSelf { name: name.clone() });
        }
        if known(current) {
            to.push(current.to_owned());
        } else {
            unknown.push(name.clone());
        }
    }
    if unknown.is_empty() {
        Ok(to)
    } else {
        Err(AddressError::Unknown { names: unknown })
    }
}

/// The lock read for the board-name locks in `dir`, the folder where each
/// running session holds its name. It is given every name of one session and
/// reads them as [`crate::queue_holder::observe_session_holder`] does: a
/// session started under an older name still holds that name's lock. With no
/// folder every session reads
/// [`crate::queue_holder::HolderObservation::Unknown`], so every name counts
/// as held.
pub fn board_locks(dir: Option<&Path>) -> impl Fn(&[String]) -> HolderObservation {
    move |names: &[String]| match dir {
        Some(dir) => observe_session_holder(dir, names),
        None => HolderObservation::Unknown(HolderUnknown::Missing),
    }
}

/// The names among `names` that are held now, in the order given.
///
/// A name is held under any of its names
/// ([`hylla_settings::BoardNames::all_names_of`]): when a starting, living
/// or lost agent's record holds one
/// ([`hylla_settings::SettingsDb::agent_held_names`]), or when `lock`, given
/// them all, does not read the session's board-name lock as free. `lock` is
/// [`crate::board_locks`] in production. It answers only on macOS; an unknown
/// answer counts as held, so no one is told a name is free when it may not be.
///
/// The lock half covers sessions started by hand with
/// `hylla serve --board-channel`. It goes when the launcher starts every
/// agent: the record alone then says who holds a name.
///
/// # Errors
/// Every failure of [`hylla_settings::SettingsDb::board_names`] and of
/// [`hylla_settings::SettingsDb::agent_held_names`], an unknown stored state
/// word among them. Nothing is guessed held or free.
pub async fn names_held<L>(
    settings: &SettingsDb,
    names: &[String],
    lock: L,
) -> Result<Vec<String>, SettingsError>
where
    L: Fn(&[String]) -> HolderObservation,
{
    if names.is_empty() {
        return Ok(Vec::new());
    }
    let board = settings.board_names().await?;
    let agents = settings.agent_held_names().await?;
    Ok(names
        .iter()
        .filter(|name| {
            let all = board.all_names_of(name);
            all.iter().any(|n| agents.contains(n.as_str())) || lock(&all) != HolderObservation::Free
        })
        .cloned()
        .collect())
}

/// What a send learns of the names it reached: which of them nobody holds
/// now, or that this could not be read. Either way the send is stored.
#[derive(Debug)]
pub enum Unheld {
    /// The names nobody holds now, in the order sent; empty when each is held.
    Names(Vec<String>),
    /// Who holds the names could not be read, and why. The caller logs it;
    /// the sender is told only [`crate::NOT_READ_NOTE`].
    NotRead(SettingsError),
}

impl Unheld {
    /// What the sender is told: the names nobody holds, and the fixed text
    /// that goes with them. `None` when every name is held. When the read
    /// failed there are no names and the text is [`crate::NOT_READ_NOTE`].
    #[must_use]
    pub fn told(&self) -> Option<(&[String], &'static str)> {
        match self {
            Self::Names(names) if names.is_empty() => None,
            Self::Names(names) => Some((names, NOT_HELD_NOTE)),
            Self::NotRead(_) => Some((&[], NOT_READ_NOTE)),
        }
    }
}

/// The names in `to`, as [`crate::address()`] returned them, that nobody holds
/// now. The developer is never among them. It says nothing of who holds the
/// others.
///
/// It never fails: a send is stored whether or not this can be read, so a
/// failed read of [`crate::names_held`] is [`crate::Unheld::NotRead`].
pub async fn not_held<L>(settings: &SettingsDb, to: &[String], lock: L) -> Unheld
where
    L: Fn(&[String]) -> HolderObservation,
{
    let agents: Vec<String> = to
        .iter()
        .filter(|n| n.as_str() != DEVELOPER)
        .cloned()
        .collect();
    match names_held(settings, &agents, lock).await {
        Ok(held) => Unheld::Names(agents.into_iter().filter(|n| !held.contains(n)).collect()),
        Err(error) => Unheld::NotRead(error),
    }
}

#[cfg(test)]
mod tests {
    use hylla_settings::{BoardAliases, BoardIdentity};

    use super::*;

    fn names() -> BoardNames {
        BoardNames::new(
            BoardAliases {
                aliases: [("orchestrator", "orch"), ("hylla-main", "orch")]
                    .into_iter()
                    .map(|(a, b)| (a.to_owned(), b.to_owned()))
                    .collect(),
            },
            ["orch", "planner"]
                .into_iter()
                .map(|n| BoardIdentity {
                    name: n.to_owned(),
                    uuid: format!("u-{n}"),
                    bound_at: "2026-10-11T00:00:00Z".to_owned(),
                    last_seen: "2026-10-11T00:00:00Z".to_owned(),
                })
                .collect(),
        )
    }

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn picks_become_current_names_each_once() {
        let n = names();
        let to = address(
            &n,
            &list(&["developer"]),
            "developer",
            &list(&["orchestrator", "planner"]),
        )
        .expect("addressed");
        assert_eq!(to, ["orch", "planner"]);
    }

    #[test]
    fn a_picked_name_nobody_has_is_refused() {
        let n = names();
        assert_eq!(
            address(&n, &[], "developer", &list(&["valv"])),
            Err(AddressError::Unknown {
                names: list(&["valv"])
            })
        );
        assert_eq!(
            address(&n, &[], "developer", &list(&["ghost", "planner", "valvé"])),
            Err(AddressError::Unknown {
                names: list(&["ghost", "valvé"])
            }),
            "every unknown name is named, not only the first"
        );
        assert_eq!(
            address(&n, &list(&["valv"]), "developer", &list(&["valv"])),
            Ok(list(&["valv"])),
            "a name the caller knows, such as a writer on the card, is known"
        );
    }

    #[test]
    fn two_names_of_one_identity_or_the_writer_are_refused_as_picks() {
        let n = names();
        assert_eq!(
            address(&n, &[], "developer", &list(&["orch", "orchestrator"])),
            Err(AddressError::Repeated {
                name: "orchestrator".to_owned()
            })
        );
        assert_eq!(
            address(&n, &[], "orch", &list(&["hylla-main"])),
            Err(AddressError::ToSelf {
                name: "hylla-main".to_owned()
            })
        );
    }
}
