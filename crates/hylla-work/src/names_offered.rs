//! Whom the screen's pickers offer when a person addresses a card or a
//! comment. A session is offered only while an agent holds its name now, so an
//! ended agent's name is hidden until a new agent takes it. The person and the
//! declared default names are always offered.
//!
//! The list reads a lock with no file as free, unlike a send
//! ([`crate::names_held`]): a session that serves the board takes its lock,
//! so no lock file means no live session on this Mac.
//!
//! The board's mark polls this read, so it stays small: a lock is looked at
//! only for a session that connected within `board.sessions`' window and that
//! no agent's record holds, never for every session ever bound.

use std::collections::BTreeMap;
use std::future::Future;
use std::path::Path;

use hylla_settings::{SettingsDb, SettingsError};

use crate::DEVELOPER;
use crate::queue_holder::{HolderObservation, HolderUnknown, observe_session_holder};

/// What the pickers read.
#[derive(Debug)]
pub struct NamesOffered {
    /// Each bound session held now, then the person, then the declared
    /// defaults, each once by its current name, in that order.
    pub offered: Vec<String>,
    /// The sessions connected within `board.sessions`' window, each of which
    /// the person may remove. Holding does not change this list.
    pub removable: Vec<String>,
    /// Each older name and the current name it means.
    pub aliases: BTreeMap<String, String>,
    /// Why the agent records could not be read, when they could not. The
    /// sessions offered are then the window's, as `removable` lists them.
    pub held_unread: Option<SettingsError>,
}

/// [`crate::names_offered_by`] with the board-name locks in `sessions`, the
/// folder where each running session holds its name. The locks are looked at
/// off the async runtime's threads, since each look opens a file. With no
/// folder the locks cannot tell, so the window decides which sessions are
/// offered.
///
/// # Errors
/// As [`crate::names_offered_by`].
pub async fn names_offered(
    settings: &SettingsDb,
    sessions: Option<&Path>,
) -> Result<NamesOffered, SettingsError> {
    let dir = sessions.map(Path::to_path_buf);
    offered_with(settings, move |asked: Vec<Vec<String>>| async move {
        let dir = dir?;
        // A look that did not finish cannot tell: the window then decides.
        tokio::task::spawn_blocking(move || {
            asked
                .iter()
                .map(|all| observe_session_holder(&dir, all))
                .collect::<Vec<_>>()
        })
        .await
        .ok()
    })
    .await
}

/// The names the pickers offer, the sessions the person may remove, and the
/// aliases that lead to them.
///
/// A session is offered when it is a bound board identity and an agent holds
/// it now, under any of its names
/// ([`hylla_settings::BoardNames::all_names_of`]): a starting, living or
/// lost agent's record holds one ([`hylla_settings::SettingsDb::agent_held_names`]),
/// or it connected within `board.sessions`' window and `lock`, given all its
/// names, does not say that no live session holds it. A name a record holds
/// that no session binds is not offered.
///
/// An answer from `lock` of a free lock, of no lock file
/// ([`crate::queue_holder::HolderUnknown::Missing`]) or of a name no lock can
/// carry means no live session holds it. Any other unknown answer cannot
/// tell, and so does `lock` `None`: a session within the window is then
/// offered. A session outside the window is offered only by a record; its
/// lock is not looked at.
///
/// When the agent records cannot be read, the sessions offered are the
/// window's, and [`NamesOffered::held_unread`] says why. That alone never
/// fails the read and never empties the list.
///
/// # Errors
/// A failure of [`hylla_settings::SettingsDb::board_names`],
/// [`hylla_settings::SettingsDb::board_sessions_shown`] (no `board.sessions`
/// row while a session is on the board among them) or
/// [`hylla_settings::SettingsDb::board_recipients`].
pub async fn names_offered_by<L>(
    settings: &SettingsDb,
    lock: Option<L>,
) -> Result<NamesOffered, SettingsError>
where
    L: Fn(&[String]) -> HolderObservation,
{
    offered_with(settings, move |asked: Vec<Vec<String>>| async move {
        let lock = lock?;
        Some(asked.iter().map(|all| lock(all)).collect())
    })
    .await
}

/// The read behind both entry points. `look` is given every name of each
/// session whose lock decides, and answers one observation for each in that
/// order, or `None` when no lock can be asked.
async fn offered_with<F, Fut>(settings: &SettingsDb, look: F) -> Result<NamesOffered, SettingsError>
where
    F: FnOnce(Vec<Vec<String>>) -> Fut,
    Fut: Future<Output = Option<Vec<HolderObservation>>>,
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
    let (held, held_unread) = match settings.agent_held_names().await {
        Ok(agents) => {
            // Each session that may be offered, in the identities' order: held
            // by a record (`None`), or within the window with its place in
            // `asked`.
            let mut candidates: Vec<(String, Option<usize>)> = Vec::new();
            let mut asked: Vec<Vec<String>> = Vec::new();
            for identity in names.identities() {
                let name = identity.name.clone();
                let all = names.all_names_of(&name);
                if all.iter().any(|n| agents.contains(n.as_str())) {
                    candidates.push((name, None));
                } else if removable.contains(&name) {
                    candidates.push((name, Some(asked.len())));
                    asked.push(all);
                }
            }
            let answers = look(asked).await;
            let held = candidates
                .into_iter()
                .filter(|(_, at)| {
                    let Some(at) = at else { return true };
                    // No answer cannot tell, and within the window that offers.
                    answers
                        .as_ref()
                        .and_then(|answers| answers.get(*at))
                        .is_none_or(|seen| !no_live_session(*seen))
                })
                .map(|(name, _)| name)
                .collect();
            (held, None)
        }
        Err(error) => (removable.clone(), Some(error)),
    };
    let mut offered: Vec<String> = Vec::new();
    let others = std::iter::once(DEVELOPER.to_owned()).chain(defaults);
    for name in held.into_iter().chain(others) {
        let current = names.current(&name).to_owned();
        if !offered.contains(&current) {
            offered.push(current);
        }
    }
    Ok(NamesOffered {
        offered,
        removable,
        aliases: names.aliases().clone(),
        held_unread,
    })
}

/// Whether a lock answer says no live session holds the name: the lock is
/// free, has no file, or the name can carry no lock. Any other answer either
/// names a holder or cannot tell.
fn no_live_session(seen: HolderObservation) -> bool {
    matches!(
        seen,
        HolderObservation::Free
            | HolderObservation::Unknown(HolderUnknown::Missing | HolderUnknown::InvalidName)
    )
}
