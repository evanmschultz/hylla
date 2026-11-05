//! How the board queues work, as one declared `settings` row
//! ([`BOARD_QUEUE_KEY`]): the words an assignment's state may take and what
//! each means to the queue, which columns hold work to hand out, which release
//! what waits on a card, how long before a silent owner counts as quiet, how
//! often a session's serve looks for work it is owed, and which events hand out
//! the next work.
//!
//! Shipped as seeded, editable data (`seed/board_queue.json`), never compiled:
//! what the queue does is the user's to declare. An absent row refuses, so a
//! queue that was never declared cannot look like an empty one.

use serde::{Deserialize, Serialize};

use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{BoardAliases, BoardNames, SettingsDb, SettingsError};

/// The `settings` key holding [`BoardQueue`].
pub const BOARD_QUEUE_KEY: &str = "board.queue";

const SEED_BOARD_QUEUE: &str = include_str!("../seed/board_queue.json");

/// What a declared state means to the queue. The names are the user's; these
/// are the only distinctions the queue's reads act on.
// A compiled list beside the declared workflow events; card refactor-one-core-after-dogfood-2026-11-05.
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
// A second event system beside workflow events; card refactor-one-core-after-dogfood-2026-11-05.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QueueTrigger {
    /// Work was assigned to the agent.
    Assigned,
    /// The agent said it is free.
    Available,
    /// The agent finished or stopped its work.
    Finished,
    /// What held the agent's work ended, or a write stopped the work it had: an
    /// assignment finished, a card reached a releasing column, a question was
    /// answered, the work's own card reached a column work is handed out from or
    /// came back from the archive, or any work of the agent's stopped, so it goes
    /// on to what is next. A session running work that stopped is also told to stop
    /// under this event, since nothing else would reach it.
    Released,
    /// A session's own serve found work the session is owed, as its channel started
    /// or at [`BoardQueue::owed_check_seconds`]. The session said nothing and no board
    /// write caused it, so none of the other events would say truly what happened, and
    /// leaving this out turns the look off alone.
    OwedCheck,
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
    /// Whole seconds an addressed item may wait unread before its owner counts
    /// as quiet, and with no word from them before they show no signal.
    pub quiet_seconds: u32,
    /// Whole seconds between a channel serve's looks for work its session is owed.
    /// A line can be lost and a write can fail, so a session that hears nothing is
    /// told again by its own serve, whatever it does or does not ask.
    pub owed_check_seconds: u32,
    /// The events that hand out next work.
    pub triggers: Vec<QueueTrigger>,
    /// The name a handed-over line is written under. Never an assignee's: a
    /// channel sends nothing a recipient wrote themselves, so assigning to
    /// this name, or an alias of it, is refused.
    pub writes_as: String,
    /// The board name who alone sets or lifts a hold and hears an escalation
    /// on a row with no owner. Required, so a board never gets a name it did
    /// not declare.
    pub holds_by: String,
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
        if self.quiet_seconds == 0 {
            return refuse("quiet_seconds is 0, so every owner would count as quiet".to_owned());
        }
        if self.owed_check_seconds == 0 {
            return refuse(
                "owed_check_seconds is 0, so a serve would look on its every tick".to_owned(),
            );
        }
        if self.writes_as.trim().is_empty() || self.writes_as.trim() != self.writes_as {
            return refuse(format!("writes_as {:?} is blank or padded", self.writes_as));
        }
        if self.holds_by.trim().is_empty() || self.holds_by.trim() != self.holds_by {
            return refuse(format!("holds_by {:?} is blank or padded", self.holds_by));
        }
        if self.holds_by == self.writes_as {
            return refuse(format!(
                "holds_by and writes_as are both {:?}, and a channel sends nothing a recipient \
                 wrote themselves, so the holder would never hear an escalation",
                self.holds_by
            ));
        }
        Ok(())
    }

    /// Refuses a holder and a writer that aliases make one name, which
    /// [`Self::check`] cannot see: the row alone says nothing about aliases.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardQueue`] saying why.
    pub fn check_names(&self, names: &BoardNames) -> Result<(), SettingsError> {
        if names.current(&self.holds_by) == names.current(&self.writes_as) {
            return Err(SettingsError::InvalidBoardQueue {
                reason: format!(
                    "holds_by {:?} and writes_as {:?} mean one name, and a channel sends nothing \
                     a recipient wrote themselves, so the holder would never hear an escalation",
                    self.holds_by, self.writes_as
                ),
            });
        }
        Ok(())
    }

    /// Refuses an alias touching the name the queue writes as: a session made to
    /// mean it could never read its own lines. This judges only a declaration being
    /// set: a row already on the board stays that session's, and every queue call
    /// goes on past it, so [`Self::check_names`], which each call runs, must not
    /// carry this. A row like that is reported by the queue's holes, because aliases
    /// stored before the queue, or a writer redeclared later, still make one.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardQueue`] naming the pair.
    pub fn check_aliases(&self, aliases: &BoardAliases) -> Result<(), SettingsError> {
        for (alias, name) in &aliases.aliases {
            if *alias == self.writes_as || *name == self.writes_as {
                return Err(SettingsError::InvalidBoardQueue {
                    reason: format!(
                        "alias {alias:?} of {name:?} touches {:?}, the name the board's queue \
                         writes as, and a channel sends nothing a recipient wrote themselves",
                        self.writes_as
                    ),
                });
            }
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

    /// A default here would be a compiled name, so a stored row without the
    /// field refuses loud and names it.
    #[tokio::test]
    async fn a_stored_row_without_holds_by_is_refused_and_never_filled_in() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut row = serde_json::to_value(shipped_board_queue().expect("seed")).expect("JSON");
        row.as_object_mut().expect("object").remove("holds_by");
        db.setting_set(BOARD_QUEUE_KEY, &row).await.expect("store");
        let refused = db.board_queue().await.expect_err("refused");
        assert!(matches!(refused, SettingsError::CorruptRow(_)), "{refused}");
        assert!(refused.to_string().contains("holds_by"), "{refused}");
    }

    /// A default here would be a compiled interval, so a stored row without the
    /// field refuses loud and names it.
    #[tokio::test]
    async fn a_stored_row_without_owed_check_seconds_is_refused_and_never_filled_in() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut row = serde_json::to_value(shipped_board_queue().expect("seed")).expect("JSON");
        row.as_object_mut()
            .expect("object")
            .remove("owed_check_seconds");
        db.setting_set(BOARD_QUEUE_KEY, &row).await.expect("store");
        let refused = db.board_queue().await.expect_err("refused");
        assert!(matches!(refused, SettingsError::CorruptRow(_)), "{refused}");
        assert!(
            refused.to_string().contains("owed_check_seconds"),
            "{refused}"
        );
    }

    /// Aliases can make a holder and a writer that differ as text one name, in
    /// either direction. Aliases of other names change nothing.
    #[test]
    fn a_holder_and_writer_that_aliases_make_one_name_are_refused() {
        let good = shipped_board_queue().expect("the seed");
        let names = |pairs: &[(&str, &str)]| {
            BoardNames::new(
                crate::BoardAliases {
                    aliases: pairs
                        .iter()
                        .map(|(a, b)| ((*a).to_owned(), (*b).to_owned()))
                        .collect(),
                },
                Vec::new(),
            )
        };
        for bad in [
            names(&[(good.writes_as.as_str(), good.holds_by.as_str())]),
            names(&[(good.holds_by.as_str(), good.writes_as.as_str())]),
        ] {
            let refused = good.check_names(&bad).expect_err("one name");
            assert!(
                matches!(refused, SettingsError::InvalidBoardQueue { .. }),
                "{refused:?}"
            );
            assert!(refused.to_string().contains(&good.holds_by), "{refused}");
            assert!(refused.to_string().contains(&good.writes_as), "{refused}");
        }
        good.check_names(&names(&[])).expect("no aliases");
        good.check_names(&names(&[("b-old", "b-new")]))
            .expect("unrelated aliases");
    }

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
        let mut empty_writer = good.clone();
        empty_writer.writes_as = String::new();
        let mut padded_writer = good.clone();
        padded_writer.writes_as = " queue".to_owned();
        let mut no_holder = good.clone();
        no_holder.holds_by = " ".to_owned();
        let mut empty_holder = good.clone();
        empty_holder.holds_by = String::new();
        let mut padded_holder = good.clone();
        padded_holder.holds_by = " lead".to_owned();
        let mut holder_is_writer = good.clone();
        holder_is_writer.holds_by.clone_from(&good.writes_as);
        let mut no_look = good.clone();
        no_look.owed_check_seconds = 0;
        let mut no_wait = good;
        no_wait.quiet_seconds = 0;
        for (what, bad) in [
            ("no_writer", no_writer),
            ("empty_writer", empty_writer),
            ("padded_writer", padded_writer),
            ("no_holder", no_holder),
            ("empty_holder", empty_holder),
            ("padded_holder", padded_holder),
            ("holder_is_writer", holder_is_writer),
            ("twice", twice),
            ("padded", padded),
            ("no_finish", no_finish),
            ("no_column", no_column),
            ("no_wait", no_wait),
            ("no_look", no_look),
        ] {
            assert!(
                matches!(bad.check(), Err(SettingsError::InvalidBoardQueue { .. })),
                "{what}: {bad:?}"
            );
        }
    }
}
