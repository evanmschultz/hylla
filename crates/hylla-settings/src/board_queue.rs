//! How the board queues work, as one declared `settings` row
//! ([`BOARD_QUEUE_KEY`]): the words an assignment's state may take and what
//! each means to the queue, which columns hold work to hand out, which release
//! what waits on a card, how long before a silent owner counts as quiet, and
//! which events hand out the next work.
//!
//! Shipped as seeded, editable data (`seed/board_queue.json`), never compiled:
//! what the queue does is the user's to declare. An absent row refuses, so a
//! queue that was never declared cannot look like an empty one.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding [`BoardQueue`].
pub const BOARD_QUEUE_KEY: &str = "board.queue";

const SEED_BOARD_QUEUE: &str = include_str!("../seed/board_queue.json");

/// What a declared state means to the queue. The names are the user's; these
/// are the only distinctions the queue's reads act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueStateMeans {
    /// Not started: may be handed out once nothing blocks it.
    Waiting,
    /// Its assignee is on it now.
    Active,
    /// Stopped until someone acts; never handed out.
    Held,
    /// Finished: it releases whatever waits on it.
    Finished,
}

/// One state an assignment may be in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct QueueState {
    /// The word for it.
    pub name: String,
    /// What it means to the queue.
    pub means: QueueStateMeans,
}

/// An event that hands an agent its next work.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueTrigger {
    /// Work was assigned to the agent.
    Assigned,
    /// The agent said it is free.
    Available,
    /// The agent finished or stopped its work.
    Finished,
    /// What held the agent's work ended: an assignment finished, a card reached
    /// a releasing column, a question was answered, or the work's own card
    /// reached a column work is handed out from.
    Released,
}

/// How the board queues work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardQueue {
    /// Every state an assignment may be in.
    pub states: Vec<QueueState>,
    /// Columns a card must be in for its assignments to be handed out.
    pub eligible_columns: Vec<String>,
    /// Columns that release whatever names the card as its blocker.
    pub released_columns: Vec<String>,
    /// Whole minutes an addressed item may wait unread before its owner counts
    /// as quiet, and with no word from them before they show no signal.
    pub quiet_minutes: u32,
    /// The events that hand out next work.
    pub triggers: Vec<QueueTrigger>,
    /// The name a handed-over line is written under. Never an assignee's: a
    /// channel sends nothing a recipient wrote themselves, so assigning to
    /// this name, or an alias of it, is refused.
    pub writes_as: String,
}

impl BoardQueue {
    /// Refuses a declaration the queue could not act on.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardQueue`] saying why.
    pub fn check(&self) -> Result<(), SettingsError> {
        let refuse = |reason: String| Err(SettingsError::InvalidBoardQueue { reason });
        for state in &self.states {
            if state.name.trim().is_empty() || state.name.trim() != state.name {
                return refuse(format!("state {:?} is blank or padded", state.name));
            }
            if self.states.iter().filter(|s| s.name == state.name).count() > 1 {
                return refuse(format!("state {:?} is declared twice", state.name));
            }
        }
        for means in [
            QueueStateMeans::Waiting,
            QueueStateMeans::Active,
            QueueStateMeans::Held,
            QueueStateMeans::Finished,
        ] {
            if !self.states.iter().any(|s| s.means == means) {
                return refuse(format!("no state means {means:?}"));
            }
        }
        if self.eligible_columns.is_empty() {
            return refuse("eligible_columns is empty, so no work could be handed out".to_owned());
        }
        if self.quiet_minutes == 0 {
            return refuse("quiet_minutes is 0, so every owner would count as quiet".to_owned());
        }
        if self.writes_as.trim().is_empty() || self.writes_as.trim() != self.writes_as {
            return refuse(format!("writes_as {:?} is blank or padded", self.writes_as));
        }
        Ok(())
    }

    /// The declared state named `name`.
    #[must_use]
    pub fn state(&self, name: &str) -> Option<&QueueState> {
        self.states.iter().find(|s| s.name == name)
    }
}

/// The shipped declaration, parsed and checked; a malformed seed is a build
/// defect surfaced as a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the seed does not parse;
/// [`SettingsError::InvalidBoardQueue`] when it would be refused.
pub fn shipped_board_queue() -> Result<BoardQueue, SettingsError> {
    let shipped: BoardQueue = serde_json::from_str(SEED_BOARD_QUEUE)?;
    shipped.check()?;
    Ok(shipped)
}

impl SettingsDb {
    /// Writes the shipped declaration unless it was seeded before, so a user's
    /// edit or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_queue(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_queue()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_QUEUE_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_QUEUE_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The declared queue; `None` when the row is absent.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] for a row that does not parse or that
    /// [`BoardQueue::check`] refuses; driver failures otherwise.
    pub async fn board_queue(&self) -> Result<Option<BoardQueue>, SettingsError> {
        let Some(entry) = self.setting_get(BOARD_QUEUE_KEY).await? else {
            return Ok(None);
        };
        let corrupt = |e: &dyn std::fmt::Display| {
            SettingsError::CorruptRow(format!("settings `{BOARD_QUEUE_KEY}`: {e}"))
        };
        let declared: BoardQueue = serde_json::from_value(entry.value).map_err(|e| corrupt(&e))?;
        declared.check().map_err(|e| corrupt(&e))?;
        Ok(Some(declared))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shipped row passes its own check, and each way a declaration could
    /// not be acted on is refused saying what is wrong.
    #[test]
    fn a_declaration_the_queue_could_not_act_on_is_refused() {
        let good = shipped_board_queue().expect("the seed");
        good.check().expect("the control passes");
        let mut twice = good.clone();
        twice.states.push(twice.states[0].clone());
        let mut padded = good.clone();
        padded.states[0].name = " queued".to_owned();
        let mut no_finish = good.clone();
        no_finish
            .states
            .retain(|s| s.means != QueueStateMeans::Finished);
        let mut no_column = good.clone();
        no_column.eligible_columns.clear();
        let mut no_writer = good.clone();
        no_writer.writes_as = " ".to_owned();
        let mut no_wait = good;
        no_wait.quiet_minutes = 0;
        for (what, bad) in [
            ("no_writer", no_writer),
            ("twice", twice),
            ("padded", padded),
            ("no_finish", no_finish),
            ("no_column", no_column),
            ("no_wait", no_wait),
        ] {
            assert!(
                matches!(bad.check(), Err(SettingsError::InvalidBoardQueue { .. })),
                "{what}: {bad:?}"
            );
        }
    }
}
