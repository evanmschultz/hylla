//! Who is running now: each agent whose board name's lock a running program holds, with the
//! record that holds the name and the queue row it is on. Every client (the command line and
//! the board tools) reads this one list, so each shows the same agents.
//!
//! The rule of the list:
//! - An agent is listed when its name's lock is held now ([`NameLock::Held`]). That is the one
//!   proof of life, read as a send reads it ([`crate::send_locks`]), under every name of the
//!   session ([`hylla_settings::BoardNames::all_names_of`]). "Running now" is the only section.
//! - A name whose lock file is there and free (it ran and runs no more) and a name with no lock
//!   file (it never ran here, or it is a serve pinned to a card) are not listed. No one is shown
//!   as gone, and nothing is deleted when an agent ends.
//! - An agent record alone proves nothing, as for a send: a starting, living or lost record whose
//!   name's lock is not held is not listed. A starting agent shows once its serve takes the lock.
//! - A lock that cannot be read is not listed, and [`AgentsRunning::unread`] says why for the
//!   first such name, so a client tells its reader the list may be short
//!   ([`AGENTS_UNREAD_NOTE`]). With no sessions folder every name is unread.
//! - An agent pinned to a card takes no lock, so it is never listed ([`PINNED_NOT_LISTED`]). Its
//!   serve binds no name and saves no record; nothing this crate reads proves it alive.
//! - The person ([`crate::DEVELOPER`] under any of its names) is not an agent and is not listed.
//!
//! The row an agent is on is the one [`crate::WorkGraph::queue_next`] answers as current for its
//! name under the caller's sight: a row on a card the sight may not see is not named, and the
//! entry then shows no row. A row that cannot be read fails the read, as it fails
//! `hylla_board_next`.
//!
//! The read writes nothing and claims nothing. It costs one lock read per bound identity, one
//! record list, one type list and one queue view, so it is read on request only (the command
//! line, the board tools), never by the board's mark poll.

use std::collections::BTreeMap;

use hylla_model::NodeId;
use hylla_settings::{AgentState, SettingsDb, SettingsError};

use crate::address::read_lock;
use crate::queue::QueueRules;
use crate::queue_holder::{HolderUnknown, NameLock};
use crate::sight::Sight;
use crate::{DEVELOPER, WorkError, WorkGraph};

/// The line every client shows under the list: why an agent pinned to a card is not in it.
pub const PINNED_NOT_LISTED: &str =
    "An agent pinned to a card takes no lock, so it is not listed here; it is reached on its card.";

/// What a client tells its reader when [`AgentsRunning::unread`] is set.
pub const AGENTS_UNREAD_NOTE: &str = "Hylla could not check who runs, so this list may miss some.";

/// What a client says when nobody is listed.
pub const NOBODY_RUNNING: &str = "Nobody is running now.";

/// Who is running now, read at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentsRunning {
    /// Each agent running now, by its current name, sorted by name.
    pub running: Vec<AgentRunning>,
    /// Why a lock could not be read, when one could not: the list may then miss an agent.
    pub unread: Option<HolderUnknown>,
    /// Whether the board declares a queue; when it does not, no entry has a row.
    pub queue_declared: bool,
}

/// One agent running now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentRunning {
    /// Its current board name.
    pub name: String,
    /// The agent record that holds the name, when one does.
    pub agent: Option<AgentHolding>,
    /// The queue row it is on now, when it is on one the caller may see.
    pub work: Option<RowHeld>,
}

/// The agent record that holds a running name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentHolding {
    /// The agent's short id.
    pub short_id: String,
    /// The name of its agent type; the type's id when no such type is stored now.
    pub type_name: String,
    /// Where the record stands.
    pub state: AgentState,
    /// The core's session string for its terminal, when it has one.
    pub terminal: Option<String>,
}

/// The queue row an agent is on now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RowHeld {
    /// The assignment's id.
    pub assignment: NodeId,
    /// The key of the card the row is on.
    pub card_key: String,
    /// That card's title.
    pub card_title: String,
    /// Which duty, where the card holds several.
    pub duty: Option<String>,
    /// Its state, a word the board's queue declares.
    pub state: String,
    /// Its place in the queue, lowest first.
    pub rank: Option<u32>,
}

/// Why who is running could not be read.
#[derive(Debug, thiserror::Error)]
pub enum AgentsRunningError {
    /// A settings read failed: the names, the records, the types or the queue, or the declared
    /// queue's holder and writer are one name.
    #[error(transparent)]
    Settings(#[from] SettingsError),
    /// The queue could not be read: a row that cannot be read, or a storage failure.
    #[error(transparent)]
    Work(#[from] WorkError),
}

/// Who is running now on the board in `work` and `settings`, each with the record that holds
/// its name and the queue row it is on, as `sight` may see it. The module doc states the rule.
///
/// `lock` is [`crate::send_locks`] in production, so the list and a send read a name the same
/// way.
///
/// # Errors
/// [`AgentsRunningError::Settings`] for a failed read of the names, the agent records, the
/// agent types or the queue, or a queue whose holder and writer the aliases make one name;
/// [`AgentsRunningError::Work`] for a queue row that cannot be read or a storage failure.
pub async fn agents_running<L>(
    work: &WorkGraph,
    settings: &SettingsDb,
    sight: &Sight,
    lock: L,
) -> Result<AgentsRunning, AgentsRunningError>
where
    L: Fn(&[String]) -> NameLock,
{
    let names = settings.board_names().await?;
    let person = names.current(DEVELOPER).to_owned();
    let mut held: Vec<String> = Vec::new();
    let mut unread = None;
    for identity in names.identities() {
        let current = names.current(&identity.name).to_owned();
        if current == person || held.contains(&current) {
            continue;
        }
        match read_lock(&names, &current, &lock) {
            NameLock::Held => held.push(current),
            NameLock::Unread(why) => {
                if unread.is_none() {
                    unread = Some(why);
                }
            }
            NameLock::Free | NameLock::NoLockFile => {}
        }
    }
    held.sort();

    let records = settings.agent_record_list(None).await?.items;
    let types: BTreeMap<String, String> = settings
        .agent_type_list(None)
        .await?
        .items
        .into_iter()
        .map(|row| (row.id, row.declaration.name))
        .collect();

    let queue = settings.board_queue().await?;
    let rows = match &queue {
        Some(queue) => {
            queue.check_names(&names)?;
            let rules = QueueRules {
                queue,
                sight,
                names: &names,
            };
            let (head, current) = work.current_rows(&held, rules).await?;
            current
                .into_iter()
                .map(|row| {
                    row.map(|row| -> Result<RowHeld, WorkError> {
                        let card = &row.record.card;
                        Ok(RowHeld {
                            card_key: head.key(card)?.to_owned(),
                            card_title: head.node_ref(card)?.title.clone().unwrap_or_default(),
                            assignment: row.id,
                            duty: row.record.duty,
                            state: row.record.state,
                            rank: row.record.rank,
                        })
                    })
                    .transpose()
                })
                .collect::<Result<Vec<_>, _>>()?
        }
        None => vec![None; held.len()],
    };

    let running = held
        .into_iter()
        .zip(rows)
        .map(|(name, row)| {
            // At most one record holds a name: a save is refused while another holds it.
            let agent = records
                .iter()
                .find(|record| record.holds_name && names.current(&record.agent.name) == name)
                .map(|record| AgentHolding {
                    short_id: record.agent.short_id.as_str().to_owned(),
                    type_name: types
                        .get(&record.agent.type_id)
                        .cloned()
                        .unwrap_or_else(|| record.agent.type_id.clone()),
                    state: record.state,
                    terminal: record.agent.terminal.clone(),
                });
            AgentRunning {
                name,
                agent,
                work: row,
            }
        })
        .collect();
    Ok(AgentsRunning {
        running,
        unread,
        queue_declared: queue.is_some(),
    })
}
