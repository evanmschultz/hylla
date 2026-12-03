//! Whom the screen's pickers offer when a person addresses a card or a
//! comment: a name is offered only when a send would accept it
//! ([`crate::address_message`]) and the offer is useful. Each name is read by
//! the send's own lock read ([`crate::send_locks`]), so an agent that ended
//! comes off the list on the next read and comes back when a new agent takes
//! the name.
//!
//! - A bound session is offered while its board-name lock is held under any
//!   of its names, and while the lock cannot be read (a send then stores the
//!   message with a note). A lock file there and none held is not offered: a
//!   send refuses it. No lock file is not offered either: every bound session
//!   took its lock when its serve started, so no lock file means it never
//!   ran here.
//! - The person is always offered.
//! - A declared default is offered unless a send would skip it: a lock file
//!   there and none held. A default that never ran is the person's
//!   declaration and a send to it is accepted, so it stays offered.
//!
//! The board's mark polls this read, so it stays small: a lock is looked at
//! only for a session that connected within `board.sessions`' window or that
//! a starting, living or lost agent's record holds, each once, and for each
//! default. A record makes a session one to look at; its lock decides. A
//! session outside the window that no record holds is not looked at, so a
//! serve started by hand that runs longer than the window is not offered.

use std::collections::{BTreeMap, BTreeSet};
use std::future::Future;
use std::path::Path;
use std::sync::Arc;

use hylla_settings::{BoardNames, SettingsDb, SettingsError};

use crate::DEVELOPER;
use crate::address::{read_lock, send_locks};
use crate::queue_holder::{HolderUnknown, NameLock};

/// What the pickers read.
#[derive(Debug)]
pub struct NamesOffered {
    /// Each bound session whose lock is held now or cannot be read, then the
    /// person, then each declared default not proven ended, each once by its
    /// current name, in that order.
    pub offered: Vec<String>,
    /// The sessions connected within `board.sessions`' window, each of which
    /// the person may remove. Locks do not change this list.
    pub removable: Vec<String>,
    /// Each older name and the current name it means.
    pub aliases: BTreeMap<String, String>,
    /// Why the agent records could not be read, when they could not. The
    /// sessions looked at are then only the window's, as `removable` lists
    /// them; their locks still decide.
    pub held_unread: Option<SettingsError>,
}

/// [`crate::names_offered_by`] with the board-name locks in `sessions`, the
/// folder where each running session holds its name, read as a send reads
/// them ([`crate::send_locks`]). The locks are looked at off the async
/// runtime's threads, since each look opens a file. With no folder given, no
/// lock can be read, so every session looked at is offered, as a send stores
/// a message for it with a note. A folder that is not there holds no lock:
/// no session has claimed a name, and a session is offered as for a name
/// with no lock file.
///
/// # Errors
/// As [`crate::names_offered_by`].
pub async fn names_offered(
    settings: &SettingsDb,
    sessions: Option<&Path>,
) -> Result<NamesOffered, SettingsError> {
    let dir = sessions.map(Path::to_path_buf);
    offered_with(settings, move |asked: Asked| async move {
        let asked = Arc::new(asked);
        let fallback = Arc::clone(&asked);
        tokio::task::spawn_blocking(move || asked.offered(&send_locks(dir.as_deref())))
            .await
            // A look that did not finish reads nothing, and an unread lock
            // offers, as a send stores the message with a note.
            .unwrap_or_else(|_| {
                fallback.offered(&|_: &[String]| {
                    NameLock::Unread(HolderUnknown::Io {
                        operation: "read the board-name locks",
                        code: None,
                    })
                })
            })
    })
    .await
}

/// The names the pickers offer, the sessions the person may remove, and the
/// aliases that lead to them.
///
/// `lock` is given every name of one session or default
/// ([`hylla_settings::BoardNames::all_names_of`]) and answers as
/// [`crate::send_locks`] does; the person is never asked. A bound session is
/// looked at when it connected within `board.sessions`' window or a
/// starting, living or lost agent's record holds one of its names
/// ([`hylla_settings::SettingsDb::agent_held_names`]), and offered when
/// `lock` answers [`NameLock::Held`] or [`NameLock::Unread`]. The person is
/// always offered. A declared default is offered unless `lock` answers
/// [`NameLock::Free`]. A name a record holds that no session binds is not
/// offered.
///
/// When the agent records cannot be read, only the window's sessions are
/// looked at, and [`NamesOffered::held_unread`] says why. That alone never
/// fails the read.
///
/// # Errors
/// A failure of [`hylla_settings::SettingsDb::board_names`],
/// [`hylla_settings::SettingsDb::board_sessions_shown`] (no `board.sessions`
/// row while a session is on the board among them) or
/// [`hylla_settings::SettingsDb::board_recipients`].
pub async fn names_offered_by<L>(
    settings: &SettingsDb,
    lock: L,
) -> Result<NamesOffered, SettingsError>
where
    L: Fn(&[String]) -> NameLock,
{
    offered_with(
        settings,
        move |asked: Asked| async move { asked.offered(&lock) },
    )
    .await
}

/// The names whose locks decide the offer, read at one moment.
struct Asked {
    names: BoardNames,
    /// The bound sessions to look at, each once, in the identities' order.
    sessions: Vec<String>,
    /// The declared defaults, as declared.
    defaults: Vec<String>,
}

impl Asked {
    /// The offered names, in order, each once by its current name, with each
    /// lock read as a send reads it ([`crate::address::read_lock`]).
    fn offered<L>(&self, lock: &L) -> Vec<String>
    where
        L: Fn(&[String]) -> NameLock,
    {
        let names = &self.names;
        let sessions = self.sessions.iter().filter(|name| {
            matches!(
                read_lock(names, name, lock),
                NameLock::Held | NameLock::Unread(_)
            )
        });
        let defaults = self
            .defaults
            .iter()
            .filter(|name| read_lock(names, name, lock) != NameLock::Free);
        let mut offered: Vec<String> = Vec::new();
        let person = DEVELOPER.to_owned();
        for name in sessions.chain(std::iter::once(&person)).chain(defaults) {
            let current = names.current(name).to_owned();
            if !offered.contains(&current) {
                offered.push(current);
            }
        }
        offered
    }
}

/// The read behind both entry points. `look` is given the names to read and
/// answers the names offered.
async fn offered_with<F, Fut>(settings: &SettingsDb, look: F) -> Result<NamesOffered, SettingsError>
where
    F: FnOnce(Asked) -> Fut,
    Fut: Future<Output = Vec<String>>,
{
    let names = settings.board_names().await?;
    let removable: Vec<String> = settings
        .board_sessions_shown()
        .await?
        .into_iter()
        .map(|i| i.name)
        .collect();
    let defaults = settings
        .board_recipients()
        .await?
        .map(|r| r.default)
        .unwrap_or_default();
    let (agents, held_unread) = match settings.agent_held_names().await {
        Ok(agents) => (agents, None),
        Err(error) => (BTreeSet::new(), Some(error)),
    };
    let sessions: Vec<String> = names
        .identities()
        .filter(|identity| {
            removable.contains(&identity.name)
                || names
                    .all_names_of(&identity.name)
                    .iter()
                    .any(|n| agents.contains(n.as_str()))
        })
        .map(|identity| identity.name.clone())
        .collect();
    let aliases = names.aliases().clone();
    let offered = look(Asked {
        names,
        sessions,
        defaults,
    })
    .await;
    Ok(NamesOffered {
        offered,
        removable,
        aliases,
        held_unread,
    })
}
