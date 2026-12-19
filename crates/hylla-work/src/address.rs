//! Who a board write reaches: the names picked for it, each turned into the
//! one current name it means, and none proven to have ended. Nothing is read out
//! of the text: an `@` the writer typed is plain text, so an email address or
//! an unpicked name never adds a recipient or refuses a write.
//!
//! A new message (a card, a comment, a question, an answer's or a follow-up's
//! other recipients, a name a recipients change adds, a settings decision) is
//! checked by [`crate::address_message`]. It is refused for a name only on
//! what the lock read saw: under at least one of the name's names a board-name
//! lock file was observed, and none of the checked names was observed held.
//! That is all it says: not which agent made the file, nor that an agent ended
//! (a removal that is refused can make the file too). A held lock under any
//! name is running. A person ([`crate::DEVELOPER`] under any of
//! its names) always is. A name with no lock file under any of its names, in a
//! sessions folder that opened and is verified, proves nothing either way and
//! is sent to with no note. An agent record alone, starting, living or lost,
//! decides nothing. A picked name nobody on the board has is refused as
//! unknown; a known name proven not running is refused as not running. Either
//! way nothing is written and the caller keeps the writer's text.
//!
//! Four limits are stated, not refused:
//! - A lock that cannot be read (no sessions folder given, a folder that is there
//!   and cannot be opened or verified, a platform with no answer, a failed read)
//!   refuses nothing: the message is stored and the sender is told
//!   [`crate::NOT_READ_NOTE`].
//! - An agent whose serve is pinned to a card takes no lock, so a pinned agent that has ended can still be messaged, and one that runs under a name whose lock file an earlier serve left is refused; card "launch-19-limit-a-pinned-agent-that-has-ended-can-still-be-messaged-2026-11-25".
//! - A lock file is never removed, so a name started again is refused until
//!   its new serve holds the lock.
//! - The lock read and the write take no common lock, so a message sent in
//!   the instant an agent ends is stored for its name.
//!
//! A reply's asker is not a new tag: an answer to an asker who is not running
//! is stored, reaches the next session that takes the name, and the sender is
//! told [`crate::NOT_HELD_NOTE`]. Items already stored for a name still go to
//! the next session that takes it; nothing is deleted when an agent ends.
//!
//! Not checked here: a queue row may name an agent that is not running
//! (assignment calls the name check alone), and the notices the core writes
//! for the queue ("Next work for ...", an ended holder's) are not new messages
//! by an agent or a person.

use std::path::Path;

use hylla_settings::{BoardNames, SettingsDb, SettingsError};

use crate::DEVELOPER;
use crate::queue_holder::{
    HolderObservation, HolderUnknown, NameLock, name_lock_read, observe_session_holder,
};

/// What a sender is told beside a reply's asker who is not running now.
pub const NOT_HELD_NOTE: &str =
    "nobody holds this name now; it is kept for the next agent that takes it";

/// What a sender is told when who runs under a name could not be read.
pub const NOT_READ_NOTE: &str =
    "Hylla could not check who holds these names now; the message is stored";

/// What a sender is told beside the default recipients left out because they
/// are not running now. Nothing is kept for them.
pub const SKIPPED_NOTE: &str = "skipped, not running now";

/// Why a new message to names proven not running now was refused, after the
/// names: the one text every client tells.
pub const NOT_ALIVE_REASON: &str = "these agents are not running now; nothing was sent; send again when they are back, or pick someone else";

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
    /// These agents are not running now: every one, so the writer fixes them
    /// all at once.
    #[error("{}: {}", names.join(", "), NOT_ALIVE_REASON)]
    NotAlive {
        /// Each name as given, in the order picked.
        names: Vec<String>,
    },
}

/// The current names a write by `writer` goes to: each of `picked`, as the
/// name it currently means. It says nothing of who is running: a send calls
/// [`crate::address_message`], a queue row this alone.
///
/// Known means a bound session ([`BoardNames::identity`]), or one of
/// `others` (people, declared defaults, the card's writers), through its
/// aliases either way.
///
/// # Errors
/// [`AddressError::Repeated`] or [`AddressError::ToSelf`] for the first such
/// pick; else [`AddressError::Unknown`] naming every unknown name.
pub(crate) fn address(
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
        if current != hylla_config::BOARD_SYSTEM && known(current) {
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

/// How the names of one new message are checked for a running agent, beside
/// the picks themselves.
#[derive(Debug, Clone, Copy, Default)]
pub struct SendTerms<'a> {
    /// Names the item already reaches, as a recipients change finds them:
    /// they are not checked again, so a change that only takes names off is
    /// never refused for a name that stays.
    pub reached: &'a [String],
    /// The asker a reply goes back to. Proven not running, the reply is
    /// still stored for them, and the sender is told [`crate::NOT_HELD_NOTE`].
    pub asker: Option<&'a str>,
    /// The picks are the declared defaults standing in for a writer who
    /// picked no one: each one proven not running is left out, and the
    /// sender is told [`crate::SKIPPED_NOTE`]; one with no lock file is sent
    /// to. When no one is left the send is refused.
    pub unpicked: bool,
}

/// Whom a new message goes to, and what its sender is told.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Addressed {
    /// The current names the message is stored for, in the order picked.
    pub to: Vec<String>,
    /// A reply's asker who is not running now; also in `to`.
    pub kept: Vec<String>,
    /// Declared defaults left out because they are not running now, each as
    /// given; not in `to`.
    pub skipped: Vec<String>,
    /// Why a lock could not be read, when one could not; the names it was
    /// read for stay in `to`. The caller logs it; the sender is told only
    /// [`crate::NOT_READ_NOTE`].
    pub unread: Option<HolderUnknown>,
}

impl Addressed {
    /// What the sender is told: the names and the fixed text that goes with
    /// them, `None` when there is nothing to tell. When more than one thing
    /// is told, the names are empty and the text names each name before its
    /// own words.
    #[must_use]
    pub fn told(&self) -> Option<(Vec<String>, String)> {
        let mut parts: Vec<(&[String], &'static str)> = Vec::new();
        if !self.kept.is_empty() {
            parts.push((&self.kept, NOT_HELD_NOTE));
        }
        if !self.skipped.is_empty() {
            parts.push((&self.skipped, SKIPPED_NOTE));
        }
        if self.unread.is_some() {
            parts.push((&[], NOT_READ_NOTE));
        }
        match parts.as_slice() {
            [] => None,
            [(names, note)] => Some((names.to_vec(), (*note).to_owned())),
            many => Some((
                Vec::new(),
                many.iter()
                    .map(|(names, note)| {
                        if names.is_empty() {
                            (*note).to_owned()
                        } else {
                            format!("{}: {note}", names.join(", "))
                        }
                    })
                    .collect::<Vec<_>>()
                    .join("; "),
            )),
        }
    }
}

/// What `lock`, given all of `name`'s names, reads of it; the person is
/// always held.
pub(crate) fn read_lock<L>(names: &BoardNames, name: &str, lock: &L) -> NameLock
where
    L: Fn(&[String]) -> NameLock,
{
    // The person under any name: an alias may rename the person, and a lock file left under
    // either name says nothing of a person.
    if names.current(name) == names.current(DEVELOPER) {
        return NameLock::Held;
    }
    lock(&names.all_names_of(name))
}

/// Whom a new message by `writer` goes to: each of `picked` as the name it
/// currently means, known on the board as a queue row's name must be, and
/// none proven not running.
///
/// `lock` is [`crate::send_locks`] in production. [`NameLock::Free`] is the
/// proof: a lock file there and none held. [`NameLock::Held`] and
/// [`NameLock::NoLockFile`] send with no note. The terms say which names are
/// not checked (`reached`), which is a reply's asker, kept with a note when
/// proven not running (`asker`), and whether the picks are the declared
/// defaults, each left out when proven not running (`unpicked`). A lock that
/// cannot be read refuses nothing: its name stays in `to` and
/// [`Addressed::unread`] says why.
///
/// # Errors
/// In this order: [`AddressError::Repeated`] or [`AddressError::ToSelf`] for
/// the first such pick; [`AddressError::Unknown`] naming every unknown name;
/// [`AddressError::NotAlive`] naming every picked name proven not running,
/// or, for unpicked defaults, every default when each one is.
pub fn address_message<L>(
    names: &BoardNames,
    others: &[String],
    writer: &str,
    picked: &[String],
    terms: SendTerms<'_>,
    lock: L,
) -> Result<Addressed, AddressError>
where
    L: Fn(&[String]) -> NameLock,
{
    let current = address(names, others, writer, picked)?;
    let asker = terms.asker.map(|a| names.current(a));
    let mut sent = Addressed::default();
    let mut not_alive: Vec<String> = Vec::new();
    // `address` returns one current name for each pick, in the order picked.
    for (name, current) in picked.iter().zip(current) {
        let reached = terms.reached.iter().any(|r| names.current(r) == current);
        let state = if reached {
            NameLock::Held
        } else {
            read_lock(names, &current, &lock)
        };
        match state {
            NameLock::Held | NameLock::NoLockFile => sent.to.push(current),
            NameLock::Unread(why) => {
                if sent.unread.is_none() {
                    sent.unread = Some(why);
                }
                sent.to.push(current);
            }
            NameLock::Free if asker == Some(current.as_str()) => {
                sent.kept.push(current.clone());
                sent.to.push(current);
            }
            NameLock::Free if terms.unpicked => sent.skipped.push(name.clone()),
            NameLock::Free => not_alive.push(name.clone()),
        }
    }
    if !not_alive.is_empty() {
        return Err(AddressError::NotAlive { names: not_alive });
    }
    if sent.to.is_empty() && !sent.skipped.is_empty() {
        return Err(AddressError::NotAlive {
            names: sent.skipped,
        });
    }
    Ok(sent)
}

/// Whom a reply to a question by `asker` goes to: the asker alone, refused
/// for nothing. An asker proven not running now ([`NameLock::Free`]) still
/// gets the reply when a session takes the name, and [`Addressed::kept`]
/// names them so the sender is told; an asker with no lock file is sent to
/// with no note.
#[must_use]
pub fn reply_to_asker<L>(names: &BoardNames, asker: &str, lock: L) -> Addressed
where
    L: Fn(&[String]) -> NameLock,
{
    let mut sent = Addressed {
        to: vec![asker.to_owned()],
        ..Addressed::default()
    };
    match read_lock(names, asker, &lock) {
        NameLock::Held | NameLock::NoLockFile => {}
        NameLock::Free => sent.kept.push(asker.to_owned()),
        NameLock::Unread(why) => sent.unread = Some(why),
    }
    sent
}

/// The lock read a send checks its names by ([`crate::address_message`]), for
/// the board-name locks in `dir`, the folder where each running session
/// holds its name. It reads each name of one session in turn, through one
/// opened folder, by [`crate::queue_holder::name_lock_read`]: a held lock on any name is
/// [`NameLock::Held`]; a lock file under some name and none held, in a folder
/// that opened and is still the one opened, is [`NameLock::Free`], since a
/// serve never removes its file; no lock file under any name there is
/// [`NameLock::NoLockFile`], since a serve pinned to a card takes none. A
/// folder that is not there reads as no lock file too: no session has claimed
/// a name. A folder that is there and cannot be opened or verified, a lock
/// that cannot be read, a platform with no answer, or no folder given reads
/// [`NameLock::Unread`].
pub fn send_locks(dir: Option<&Path>) -> impl Fn(&[String]) -> NameLock {
    move |names: &[String]| match dir {
        Some(dir) => name_lock_read(dir, names),
        None => NameLock::Unread(HolderUnknown::Missing),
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
/// It is the read an ended holder's notice makes. A send does not use it: a
/// new message is refused only for a name whose lock file is there and free
/// ([`crate::address_message`]), and a record alone does not count there.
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

#[cfg(test)]
mod tests {
    use hylla_settings::{BoardAliases, BoardIdentity};

    use super::*;

    fn names() -> BoardNames {
        BoardNames::new(
            BoardAliases {
                aliases: [
                    ("orchestrator", "orch"),
                    ("hylla-main", "orch"),
                    ("planner-old", "planner"),
                ]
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
    fn a_system_writer_is_not_an_address() {
        assert!(matches!(
            address_message(
                &names(),
                &list(&["system"]),
                "developer",
                &list(&["system"]),
                SendTerms::default(),
                |_| unreachable!("not a session")
            ),
            Err(AddressError::Unknown { .. })
        ));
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
    /// A lock read where `orch` is held, `unread` cannot be read, `pinned`
    /// has no lock file, and every other lock file is there and free.
    fn locks(session: &[String]) -> NameLock {
        if session.iter().any(|n| n == "orch") {
            NameLock::Held
        } else if session.iter().any(|n| n == "unread") {
            NameLock::Unread(HolderUnknown::UnsupportedPlatform)
        } else if session.iter().any(|n| n == "pinned") {
            NameLock::NoLockFile
        } else {
            NameLock::Free
        }
    }

    fn send(
        others: &[&str],
        writer: &str,
        picked: &[&str],
        terms: SendTerms<'_>,
    ) -> Result<Addressed, AddressError> {
        address_message(&names(), &list(others), writer, &list(picked), terms, locks)
    }

    /// A person renamed by an alias is still the person: a lock file there and free under
    /// either name refuses nothing and tells nothing.
    #[test]
    fn a_renamed_person_is_always_sent_to() {
        let renamed = BoardNames::new(
            BoardAliases {
                aliases: [("developer".to_owned(), "evan".to_owned())]
                    .into_iter()
                    .collect(),
            },
            Vec::new(),
        );
        let every_lock_free = |_: &[String]| NameLock::Free;
        for picked in ["developer", "evan"] {
            let sent = address_message(
                &renamed,
                &list(&["developer"]),
                "orch",
                &list(&[picked]),
                SendTerms::default(),
                every_lock_free,
            )
            .unwrap_or_else(|e| panic!("{picked}: the person is refused: {e}"));
            assert_eq!(sent.to, ["evan"], "{picked}");
            assert_eq!(sent.told(), None, "{picked}");
        }
        let kept = reply_to_asker(&renamed, "developer", every_lock_free);
        assert_eq!(kept.told(), None, "a reply to the person tells nothing");
        // The control: under the same read, a name that is not the person is still refused.
        assert_eq!(
            address_message(
                &renamed,
                &list(&["developer", "valv"]),
                "orch",
                &list(&["evan", "valv"]),
                SendTerms::default(),
                every_lock_free,
            )
            .map(|sent| sent.to),
            Err(AddressError::NotAlive {
                names: list(&["valv"])
            })
        );
    }

    #[test]
    fn a_message_reaches_a_running_agent_and_the_person() {
        let sent = send(
            &["developer"],
            "planner",
            &["orchestrator", "developer"],
            SendTerms::default(),
        )
        .expect("both are running");
        assert_eq!(sent.to, ["orch", "developer"]);
        assert_eq!(sent.told(), None);
    }

    #[test]
    fn every_name_not_running_is_refused_at_once_after_the_name_checks() {
        assert_eq!(
            send(
                &["valv"],
                "developer",
                &["planner", "orch", "valv"],
                SendTerms::default()
            ),
            Err(AddressError::NotAlive {
                names: list(&["planner", "valv"])
            }),
            "a bound session and a writer on the card, neither running, are both named"
        );
        assert_eq!(
            send(
                &[],
                "developer",
                &["planner", "ghost"],
                SendTerms::default()
            ),
            Err(AddressError::Unknown {
                names: list(&["ghost"])
            }),
            "an unknown name is refused as unknown before any name is refused as not running"
        );
        assert_eq!(
            send(
                &[],
                "developer",
                &["planner", "planner"],
                SendTerms::default()
            ),
            Err(AddressError::Repeated {
                name: "planner".to_owned()
            })
        );
    }

    #[test]
    fn a_lock_that_cannot_be_read_refuses_nothing_and_is_told() {
        let sent =
            send(&["unread"], "developer", &["unread"], SendTerms::default()).expect("stored");
        assert_eq!(sent.to, ["unread"]);
        assert_eq!(sent.unread, Some(HolderUnknown::UnsupportedPlatform));
        assert_eq!(sent.told(), Some((Vec::new(), NOT_READ_NOTE.to_owned())));
    }

    /// A name with no lock file under any of its names proves nothing, so it
    /// is sent to with no note: a serve pinned to a card takes no lock. Fails
    /// when the lack of a lock file is read as not running.
    #[test]
    fn a_name_with_no_lock_file_is_sent_to_with_no_note() {
        let sent = send(
            &["pinned"],
            "developer",
            &["pinned", "orch"],
            SendTerms::default(),
        )
        .expect("no proof it ended");
        assert_eq!(sent.to, ["pinned", "orch"]);
        assert_eq!(sent.told(), None);
        assert_eq!(
            send(
                &["pinned"],
                "developer",
                &["pinned", "planner"],
                SendTerms::default()
            ),
            Err(AddressError::NotAlive {
                names: list(&["planner"])
            }),
            "control: a lock file there and free is refused"
        );
        let reply = reply_to_asker(&names(), "pinned", locks);
        assert_eq!(reply.to, ["pinned"]);
        assert_eq!(
            reply.told(),
            None,
            "an asker with no lock file gets no note"
        );
    }

    #[test]
    fn a_name_already_reached_is_not_checked_again() {
        let reached = list(&["planner"]);
        let sent = send(
            &[],
            "developer",
            &["planner", "orch"],
            SendTerms {
                reached: &reached,
                ..SendTerms::default()
            },
        )
        .expect("only an added name is checked");
        assert_eq!(sent.to, ["planner", "orch"]);
    }

    #[test]
    fn a_replys_asker_not_running_is_kept_and_any_other_pick_is_checked() {
        let terms = SendTerms {
            asker: Some("planner"),
            ..SendTerms::default()
        };
        let sent =
            send(&[], "developer", &["planner", "orch"], terms).expect("stored for the asker");
        assert_eq!(sent.to, ["planner", "orch"]);
        assert_eq!(
            sent.told(),
            Some((list(&["planner"]), NOT_HELD_NOTE.to_owned()))
        );
        assert_eq!(
            send(&["valv"], "developer", &["planner", "valv"], terms),
            Err(AddressError::NotAlive {
                names: list(&["valv"])
            })
        );
        let reply = reply_to_asker(&names(), "planner", locks);
        assert_eq!(reply.to, ["planner"]);
        assert_eq!(reply.kept, ["planner"]);
    }

    #[test]
    fn unpicked_defaults_not_running_are_skipped_and_none_running_is_refused() {
        let terms = SendTerms {
            unpicked: true,
            ..SendTerms::default()
        };
        let sent = send(&["valv"], "developer", &["valv", "orch"], terms).expect("orch runs");
        assert_eq!(sent.to, ["orch"]);
        assert_eq!(
            sent.told(),
            Some((list(&["valv"]), SKIPPED_NOTE.to_owned()))
        );
        assert_eq!(
            send(&["valv"], "developer", &["valv", "planner"], terms),
            Err(AddressError::NotAlive {
                names: list(&["valv", "planner"])
            })
        );
        assert_eq!(
            send(
                &["valv", "developer"],
                "orch",
                &["developer", "valv"],
                terms
            )
            .expect("the person always runs")
            .to,
            ["developer"]
        );
        let sent = send(&["valv", "pinned"], "developer", &["valv", "pinned"], terms)
            .expect("a default with no lock file is sent to");
        assert_eq!(sent.to, ["pinned"]);
        assert_eq!(sent.skipped, ["valv"]);
    }

    #[test]
    fn an_asker_and_a_skipped_default_are_read_under_any_of_their_names() {
        let asker = SendTerms {
            asker: Some("planner-old"),
            ..SendTerms::default()
        };
        let sent = send(&[], "developer", &["planner"], asker).expect("stored for the asker");
        assert_eq!(sent.to, ["planner"]);
        assert_eq!(
            sent.kept,
            ["planner"],
            "the asker's older name means the pick"
        );
        let unpicked = SendTerms {
            unpicked: true,
            ..SendTerms::default()
        };
        let sent = send(&[], "developer", &["planner-old", "orch"], unpicked).expect("orch runs");
        assert_eq!(sent.to, ["orch"]);
        assert_eq!(
            sent.skipped,
            ["planner-old"],
            "a skipped default is named as given"
        );
        assert_eq!(
            send(&[], "developer", &["planner-old"], unpicked),
            Err(AddressError::NotAlive {
                names: list(&["planner-old"])
            }),
            "the refusal names each default as given"
        );
        let reply = reply_to_asker(&names(), "hylla-main", locks);
        assert_eq!(reply.to, ["hylla-main"], "the asker is stored as asked");
        assert!(
            reply.kept.is_empty(),
            "held under its current name: {reply:?}"
        );
    }

    #[test]
    fn several_things_told_name_each_name_in_the_words() {
        let sent = Addressed {
            to: list(&["planner"]),
            kept: list(&["planner"]),
            skipped: list(&["valv", "lagom"]),
            unread: Some(HolderUnknown::UnsupportedPlatform),
        };
        assert_eq!(
            sent.told(),
            Some((
                Vec::new(),
                format!("planner: {NOT_HELD_NOTE}; valv, lagom: {SKIPPED_NOTE}; {NOT_READ_NOTE}")
            ))
        );
    }

    /// The real read: no lock file is [`NameLock::NoLockFile`], a claim
    /// dropped leaves a free lock file, a folder that is not there is no lock file
    /// too, and no folder given is unread. Fails when a name that never ran reads
    /// free, or a free lock file reads as none.
    #[test]
    fn a_send_reads_no_lock_file_a_free_lock_and_no_folder_apart() {
        let dir = tempfile::tempdir().expect("sessions");
        let read = send_locks(Some(dir.path()));
        let seen = read(&list(&["planner"]));
        if cfg!(target_os = "macos") {
            assert_eq!(seen, NameLock::NoLockFile);
            let ran = tempfile::tempdir().expect("sessions");
            drop(hylla_settings::claim_board_name(ran.path(), "planner").expect("claimed"));
            assert_eq!(
                send_locks(Some(ran.path()))(&list(&["planner"])),
                NameLock::Free
            );
        } else {
            assert!(matches!(seen, NameLock::Unread(_)), "{seen:?}");
        }
        let absent = dir.path().join("absent");
        let seen = send_locks(Some(&absent))(&list(&["planner"]));
        if cfg!(target_os = "macos") {
            assert_eq!(
                seen,
                NameLock::NoLockFile,
                "a sessions folder that is not there means nobody holds a name"
            );
        } else {
            assert!(matches!(seen, NameLock::Unread(_)), "{seen:?}");
        }
        assert_eq!(
            send_locks(None)(&list(&["planner"])),
            NameLock::Unread(HolderUnknown::Missing)
        );
        assert_eq!(
            board_locks(Some(dir.path()))(&list(&["planner"])),
            if cfg!(target_os = "macos") {
                HolderObservation::Unknown(HolderUnknown::Missing)
            } else {
                HolderObservation::Unknown(HolderUnknown::UnsupportedPlatform)
            },
            "the queue's reader keeps a missing file unknown"
        );
    }
}
