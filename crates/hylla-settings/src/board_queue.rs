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
//!
//! Who sets and lifts holds is [`HoldsBy`]: one board name, or a list of name
//! patterns, so a family of sessions such as `orch`, `orch1` and `orch2` can hold
//! the queue together.

use std::fmt;

use serde::de::{self, SeqAccess, Visitor};
use serde::ser::SerializeSeq;
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::key_shape::key_like;
use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{BoardAliases, BoardNames, NamePattern, NamePatternError, SettingsDb, SettingsError};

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

/// The refusal of a `holds_by` that names no one.
const NO_HOLDER: &str = "holds_by is empty, so no session could set or lift a hold";

/// One entry of a [`HoldsBy`] list: its text as written, and the pattern it parses to.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Entry {
    text: String,
    pattern: Result<NamePattern, NamePatternError>,
}

impl Entry {
    /// The entry's pattern, when it parsed.
    fn pattern(&self) -> Option<&NamePattern> {
        self.pattern.as_ref().ok()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Form {
    /// One name, read as written and never parsed as a pattern.
    Name(String),
    /// Name patterns, in the order written.
    List(Vec<Entry>),
}

/// Who alone sets or lifts a hold: one board name, or a list of name patterns
/// ([`NamePattern`]), such as `["orch", "orch{n}"]`.
///
/// One name is stored as a bare string, and every other value as a list, so each value has
/// one stored form. A bare string reads as one name, exactly as written, and is never parsed
/// as a pattern, so any stored name keeps reading as it was written. A list reads entry
/// by entry. An entry that is not a pattern matches nothing, and [`BoardQueue::check`]
/// refuses it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HoldsBy(Form);

impl HoldsBy {
    /// One board name, matched only by itself and never parsed as a pattern.
    #[must_use]
    pub fn one(name: impl Into<String>) -> Self {
        Self(Form::Name(name.into()))
    }

    /// A list of name patterns, each entry as written. A list of exactly one entry with no
    /// slot is that one name, as [`Self::one`] gives it, so each value has one form. An entry
    /// that is not a pattern is kept as written, so a check can say what is wrong with it.
    #[must_use]
    pub fn patterns<I>(entries: I) -> Self
    where
        I: IntoIterator,
        I::Item: Into<String>,
    {
        let entries: Vec<Entry> = entries
            .into_iter()
            .map(|text| {
                let text = text.into();
                Entry {
                    pattern: NamePattern::parse(&text),
                    text,
                }
            })
            .collect();
        if let [only] = entries.as_slice()
            && only.pattern().is_some_and(|pattern| !pattern.has_number())
        {
            return Self::one(only.text.clone());
        }
        Self(Form::List(entries))
    }

    /// The one name, when this is one name and not a list.
    #[must_use]
    pub fn one_name(&self) -> Option<&str> {
        match &self.0 {
            Form::Name(name) => Some(name),
            Form::List(_) => None,
        }
    }

    /// Each entry's text as written, in order; the one name alone when this is one name.
    #[must_use]
    pub fn texts(&self) -> Vec<&str> {
        match &self.0 {
            Form::Name(name) => vec![name.as_str()],
            Form::List(entries) => entries.iter().map(|entry| entry.text.as_str()).collect(),
        }
    }

    /// Whether `name`, exactly as given, is matched: by the one name, or by any entry's
    /// pattern. Aliases are not followed here; [`BoardQueue::holds`] follows them.
    #[must_use]
    pub fn matches(&self, name: &str) -> bool {
        match &self.0 {
            Form::Name(one) => one == name,
            Form::List(entries) => entries
                .iter()
                .filter_map(Entry::pattern)
                .any(|pattern| pattern.matches(name)),
        }
    }

    /// The entries that each name one name, in order: the one name, or each list entry
    /// with no slot.
    fn literals(&self) -> Vec<&str> {
        match &self.0 {
            Form::Name(name) => vec![name.as_str()],
            Form::List(entries) => entries
                .iter()
                .filter(|entry| entry.pattern().is_some_and(|pattern| !pattern.has_number()))
                .map(|entry| entry.text.as_str())
                .collect(),
        }
    }

    /// The entries as written, with the names they cover when a pattern covers many, for
    /// the words of a refusal: `` `orch`, `orch{n}` (orch, orch1, orch2, …) ``.
    #[must_use]
    pub fn describe(&self) -> String {
        let shown = self
            .texts()
            .iter()
            .map(|text| format!("`{text}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let Form::List(entries) = &self.0 else {
            return shown;
        };
        let mut covered = Vec::new();
        let mut open = false;
        for pattern in entries.iter().filter_map(Entry::pattern) {
            open |= pattern.has_number();
            covered.extend(pattern.examples());
        }
        if open {
            format!("{shown} ({}, …)", covered.join(", "))
        } else {
            shown
        }
    }

    /// Refuses a value no reader could act on. A bare string is checked as one name only;
    /// it is never parsed as a pattern.
    fn check_read(&self) -> Result<(), String> {
        match &self.0 {
            Form::Name(name) => {
                if name.trim().is_empty() || name.trim() != name {
                    return Err(format!("holds_by {name:?} is blank or padded"));
                }
            }
            Form::List(entries) => {
                if entries.is_empty() {
                    return Err(NO_HOLDER.to_owned());
                }
                for (at, entry) in entries.iter().enumerate() {
                    if let Err(why) = &entry.pattern {
                        return Err(format!(
                            "holds_by entry {} is not a name pattern: {why}",
                            at + 1
                        ));
                    }
                }
            }
        }
        Ok(())
    }

    /// Refuses a value being set that its writer cannot have meant. A key-like entry is
    /// refused first, so no later refusal echoes its text.
    fn check_input(&self) -> Result<(), String> {
        for (at, text) in self.texts().into_iter().enumerate() {
            if let Some(rule) = key_like(text) {
                return Err(format!(
                    "holds_by entry {} looks like a key ({rule}); its text is left out",
                    at + 1
                ));
            }
        }
        match &self.0 {
            Form::Name(name) if name.contains(['{', '}']) => Err(format!(
                "holds_by {name:?} is one name, and a name holds no slot; to give a pattern \
                 write a list: [\"orch{{n}}\"]"
            )),
            Form::Name(name) if !hylla_config::is_board_name(name) => Err(format!(
                "holds_by {name:?} is no board name a serve can bind: a board name holds only \
                 lowercase letters, digits, '-', '_' and '.'"
            )),
            Form::Name(_) => Ok(()),
            Form::List(entries) => {
                self.check_read()?;
                for (at, entry) in entries.iter().enumerate() {
                    if entries[..at].iter().any(|before| before.text == entry.text) {
                        return Err(format!("holds_by lists {:?} twice", entry.text));
                    }
                }
                Ok(())
            }
        }
    }
}

impl Serialize for HoldsBy {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match &self.0 {
            Form::Name(name) => serializer.serialize_str(name),
            Form::List(entries) => {
                let mut seq = serializer.serialize_seq(Some(entries.len()))?;
                for entry in entries {
                    seq.serialize_element(&entry.text)?;
                }
                seq.end()
            }
        }
    }
}

impl<'de> Deserialize<'de> for HoldsBy {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Shape;

        impl<'de> Visitor<'de> for Shape {
            type Value = HoldsBy;

            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("one board name, or a list of name patterns")
            }

            fn visit_str<E: de::Error>(self, name: &str) -> Result<HoldsBy, E> {
                Ok(HoldsBy::one(name))
            }

            fn visit_seq<A: SeqAccess<'de>>(self, mut seq: A) -> Result<HoldsBy, A::Error> {
                let mut entries = Vec::new();
                while let Some(entry) = seq.next_element::<String>()? {
                    entries.push(entry);
                }
                Ok(HoldsBy::patterns(entries))
            }
        }

        deserializer.deserialize_any(Shape)
    }
}

/// How the board queues work.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardQueue {
    /// Every state an assignment may be in.
    pub states: Vec<QueueState>,
    /// Columns a card must be in for its assignments to be handed out.
    pub eligible_columns: Vec<String>,
    /// Columns that release whatever names the card as its blocker, and whatever waits on a
    /// duty on that card.
    pub released_columns: Vec<String>,
    /// The column a card enters once a release leaves one of its rows waiting on nothing
    /// open, written as [`Self::writes_as`]: "cards that were blocked move into running the
    /// moment the blocking card is moved to done". When given, one of
    /// [`Self::eligible_columns`] and none of [`Self::released_columns`]. Absent, the queue
    /// moves no card. An absent field is never written, so a row stored without it keeps the
    /// keys a reader that does not know the field accepts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub moves_into: Option<String>,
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
    /// Who alone sets or lifts a hold, and who hears an escalation on a row with
    /// no owner ([`Self::escalation_name`]). Required, so a board never gets a name
    /// it did not declare.
    pub holds_by: HoldsBy,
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
        if let Some(into) = &self.moves_into {
            if !self.eligible_columns.contains(into) {
                return refuse(format!(
                    "moves_into {into:?} is not one of eligible_columns, so a card moved there \
                     would hand out no work"
                ));
            }
            if self.released_columns.contains(into) {
                return refuse(format!(
                    "moves_into {into:?} is one of released_columns, so a card moved there \
                     would release its own work"
                ));
            }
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
        self.holds_by.check_read().or_else(refuse)?;
        if self.holds_by.matches(&self.writes_as) {
            return refuse(format!(
                "holds_by {} matches writes_as {:?}, and a channel sends nothing a recipient \
                 wrote themselves, so the holder would never hear an escalation",
                self.holds_by.describe(),
                self.writes_as
            ));
        }
        Ok(())
    }

    /// Refuses a declaration being set: what [`Self::check`] and [`Self::check_names`]
    /// refuse, and a `holds_by` its writer cannot have meant. That is an empty list, an
    /// entry that is not a name pattern, a bare string holding a brace, an entry listed
    /// twice, and an entry that looks like a key. A `holds_by` that matches `writes_as` is
    /// refused by [`Self::check`], and one that matches a name aliases make it by
    /// [`Self::check_names`]. A list that matches no session now is taken: the role may go
    /// to a name that has not started yet. Only a set runs this, never a read, so a row
    /// stored before keeps reading.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardQueue`] saying why.
    pub fn check_set(&self, names: &BoardNames) -> Result<(), SettingsError> {
        let refuse = |reason: String| SettingsError::InvalidBoardQueue { reason };
        self.holds_by.check_input().map_err(refuse)?;
        self.check()?;
        self.check_names(names)
    }

    /// Whether `who` is a session that sets and lifts holds: its current name is one
    /// `holds_by` matches, or a name `holds_by` gives as one name means it, through an
    /// alias, so a holder stored under an older name still means its session.
    #[must_use]
    pub fn holds(&self, names: &BoardNames, who: &str) -> bool {
        let current = names.current(who);
        self.holds_by.matches(current)
            || self
                .holds_by
                .literals()
                .into_iter()
                .any(|name| names.current(name) == current)
    }

    /// The one name an escalation goes to: the first entry of `holds_by` that names one
    /// name, by its current name. With none, the bound session `holds_by` matches that was
    /// seen last, else the words of [`HoldsBy::describe`]. "Last" compares the parsed
    /// times ([`crate::rfc3339_instant`]), then the names; a time that does not parse never
    /// wins over one that does.
    #[must_use]
    pub fn escalation_name(&self, names: &BoardNames) -> String {
        if let Some(first) = self.holds_by.literals().first() {
            return names.current(first).to_owned();
        }
        names
            .identities()
            .filter(|identity| self.holds(names, &identity.name))
            .max_by_key(|identity| (crate::rfc3339_instant(&identity.last_seen), &identity.name))
            .map_or_else(
                || self.holds_by.describe(),
                |identity| identity.name.clone(),
            )
    }

    /// Every name that may hold the queue now, each once by its current name: each entry
    /// that names one name, then each bound session `holds_by` matches.
    #[must_use]
    pub fn holder_names(&self, names: &BoardNames) -> Vec<String> {
        let literals = self
            .holds_by
            .literals()
            .into_iter()
            .map(|name| names.current(name).to_owned());
        let bound = names
            .identities()
            .filter(|identity| self.holds(names, &identity.name))
            .map(|identity| identity.name.clone());
        let mut found: Vec<String> = Vec::new();
        for name in literals.chain(bound) {
            if !found.contains(&name) {
                found.push(name);
            }
        }
        found
    }

    /// Whether `writes_as`, or any name aliases make it, is one that holds the queue.
    fn writes_as_is_held(&self, names: &BoardNames) -> bool {
        names
            .all_names_of(&self.writes_as)
            .iter()
            .any(|name| self.holds(names, name))
    }

    /// Refuses a holder and a writer that aliases make one name, which
    /// [`Self::check`] cannot see: the row alone says nothing about aliases.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardQueue`] saying why.
    pub fn check_names(&self, names: &BoardNames) -> Result<(), SettingsError> {
        if self.writes_as_is_held(names) {
            return Err(SettingsError::InvalidBoardQueue {
                reason: format!(
                    "holds_by {} and writes_as {:?} mean one name, and a channel sends nothing \
                     a recipient wrote themselves, so the holder would never hear an escalation",
                    self.holds_by.describe(),
                    self.writes_as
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

    /// A row stored without `moves_into`, as a build that does not know the field stored
    /// it, reads as `None` and keeps exactly its keys through a read and a write by this
    /// program, so a reader that refuses unknown fields still takes it.
    /// Red: on `BoardQueue::moves_into`, delete `skip_serializing_if = "Option::is_none"`.
    #[tokio::test]
    async fn a_stored_row_without_moves_into_reads_and_stays_without_it() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut row = serde_json::to_value(shipped_board_queue().expect("seed")).expect("JSON");
        row.as_object_mut().expect("object").remove("moves_into");
        let keys = |value: &serde_json::Value| -> std::collections::BTreeSet<String> {
            value.as_object().expect("object").keys().cloned().collect()
        };
        let first = keys(&row);
        db.setting_set(BOARD_QUEUE_KEY, &row).await.expect("store");
        let read = db.board_queue().await.expect("reads").expect("declared");
        assert_eq!(read.moves_into, None);
        let written = serde_json::to_value(&read).expect("JSON");
        db.setting_set(BOARD_QUEUE_KEY, &written)
            .await
            .expect("write back");
        let raw = db
            .setting_get(BOARD_QUEUE_KEY)
            .await
            .expect("read")
            .expect("stored");
        assert!(raw.value.get("moves_into").is_none(), "{}", raw.value);
        assert_eq!(keys(&raw.value), first);
    }

    /// A declaration as a build before `moves_into` stored it, read and written back by this
    /// program, still decodes under that build's shape, which refuses unknown fields, and to
    /// the same values: with a list of holder patterns, and with one holder name.
    /// Red: on `BoardQueue::moves_into`, delete `skip_serializing_if = "Option::is_none"`.
    #[tokio::test]
    async fn a_row_stored_before_moves_into_still_reads_by_that_builds_shape() {
        /// The stored shape before `moves_into`: a frozen copy, unknown fields refused.
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Before {
            states: Vec<StateBefore>,
            eligible_columns: Vec<String>,
            released_columns: Vec<String>,
            quiet_seconds: u32,
            owed_check_seconds: u32,
            triggers: Vec<String>,
            writes_as: String,
            holds_by: HoldsBefore,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(deny_unknown_fields)]
        struct StateBefore {
            name: String,
            means: String,
        }
        #[derive(Debug, PartialEq, Deserialize)]
        #[serde(untagged)]
        enum HoldsBefore {
            Name(String),
            Patterns(Vec<String>),
        }
        const STORED: [&str; 2] = [
            r#"{"states":[{"name":"queued","means":"waiting"},{"name":"started","means":"active"},
                {"name":"blocked","means":"held"},{"name":"done","means":"finished"}],
                "eligible_columns":["ready","running"],"released_columns":["done"],
                "quiet_seconds":3600,"owed_check_seconds":300,
                "triggers":["assigned","available","finished","released","owed_check"],
                "writes_as":"queue","holds_by":["orch","orch{n}"]}"#,
            r#"{"states":[{"name":"queued","means":"waiting"},{"name":"started","means":"active"},
                {"name":"blocked","means":"held"},{"name":"done","means":"finished"}],
                "eligible_columns":["ready","running"],"released_columns":["done"],
                "quiet_seconds":900,"owed_check_seconds":120,
                "triggers":["assigned","finished","released"],
                "writes_as":"queue","holds_by":"orch"}"#,
        ];
        for stored in STORED {
            let row: serde_json::Value = serde_json::from_str(stored).expect("JSON");
            let before: Before = serde_json::from_value(row.clone()).expect("the shape before");
            let db = SettingsDb::open_in_memory().await.expect("open");
            db.setting_set(BOARD_QUEUE_KEY, &row).await.expect("store");
            let read = db.board_queue().await.expect("reads").expect("declared");
            assert_eq!(read.moves_into, None, "{stored}");
            db.setting_set(BOARD_QUEUE_KEY, &serde_json::to_value(&read).expect("JSON"))
                .await
                .expect("write back");
            let raw = db
                .setting_get(BOARD_QUEUE_KEY)
                .await
                .expect("read")
                .expect("stored");
            let after: Before = serde_json::from_value(raw.value.clone())
                .unwrap_or_else(|e| panic!("the shape before refuses {}: {e}", raw.value));
            assert_eq!(after, before, "{}", raw.value);
        }
    }

    /// The seed gives a new store the move into `running`.
    /// Red: in `seed/board_queue.json`, delete the `moves_into` line.
    #[tokio::test]
    async fn the_seed_gives_a_new_store_the_move() {
        assert_eq!(
            shipped_board_queue().expect("seed").moves_into.as_deref(),
            Some("running")
        );
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_queue().await.expect("seed");
        let read = db.board_queue().await.expect("reads").expect("declared");
        assert_eq!(read.moves_into.as_deref(), Some("running"));
    }

    /// A row that gives `moves_into` reads it, and a declaration whose column is a
    /// releasing column, or no column work is handed out from, is refused, naming the
    /// field.
    /// Red: in `BoardQueue::check`, delete the `is not one of eligible_columns` refusal.
    #[test]
    fn moves_into_is_an_eligible_column_that_releases_nothing() {
        let good = shipped_board_queue().expect("the seed");
        let row = serde_json::to_value(&good).expect("JSON");
        assert_eq!(row["moves_into"], "running");
        for column in ["done", "nowhere", "backlog"] {
            let bad = BoardQueue {
                moves_into: Some(column.to_owned()),
                ..good.clone()
            };
            let refused = bad.check().expect_err(column);
            assert!(
                matches!(refused, SettingsError::InvalidBoardQueue { .. }),
                "{column}: {refused:?}"
            );
            assert!(
                refused.to_string().contains("moves_into"),
                "{column}: {refused}"
            );
        }
        let mut released = good.clone();
        released.eligible_columns.push("done".to_owned());
        released.moves_into = Some("done".to_owned());
        let refused = released.check().expect_err("released");
        assert!(
            refused.to_string().contains("is one of released_columns"),
            "{refused}"
        );
        BoardQueue {
            moves_into: Some("ready".to_owned()),
            ..good.clone()
        }
        .check()
        .expect("another eligible column");
        BoardQueue {
            moves_into: None,
            ..good
        }
        .check()
        .expect("no column");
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
        let holder = good.holds_by.texts()[0].to_owned();
        for bad in [
            names(&[(good.writes_as.as_str(), holder.as_str())]),
            names(&[(holder.as_str(), good.writes_as.as_str())]),
        ] {
            let refused = good.check_names(&bad).expect_err("one name");
            assert!(
                matches!(refused, SettingsError::InvalidBoardQueue { .. }),
                "{refused:?}"
            );
            assert!(refused.to_string().contains(&holder), "{refused}");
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
        no_holder.holds_by = HoldsBy::one(" ");
        let mut empty_holder = good.clone();
        empty_holder.holds_by = HoldsBy::one("");
        let mut padded_holder = good.clone();
        padded_holder.holds_by = HoldsBy::one(" lead");
        let mut no_entry = good.clone();
        no_entry.holds_by = HoldsBy::patterns(Vec::<String>::new());
        let mut bad_entry = good.clone();
        bad_entry.holds_by = HoldsBy::patterns(["orch", "ORCH{n}"]);
        let mut holder_is_writer = good.clone();
        holder_is_writer.holds_by = HoldsBy::one(good.writes_as.clone());
        let mut pattern_is_writer = good.clone();
        pattern_is_writer.holds_by = HoldsBy::patterns(["orch", "queue{n}"]);
        pattern_is_writer.writes_as = "queue1".to_owned();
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
            ("no_entry", no_entry),
            ("bad_entry", bad_entry),
            ("holder_is_writer", holder_is_writer),
            ("pattern_is_writer", pattern_is_writer),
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

    fn queue_held_by(holds_by: HoldsBy) -> BoardQueue {
        BoardQueue {
            holds_by,
            ..shipped_board_queue().expect("the seed")
        }
    }

    fn identity(name: &str, last_seen: &str) -> crate::BoardIdentity {
        crate::BoardIdentity {
            name: name.to_owned(),
            uuid: format!("uuid-{name}"),
            bound_at: last_seen.to_owned(),
            last_seen: last_seen.to_owned(),
        }
    }

    fn bound(identities: Vec<crate::BoardIdentity>) -> BoardNames {
        BoardNames::new(BoardAliases::default(), identities)
    }

    /// The shipped default holds `orch` and every `orch{n}`, and no other name.
    /// Red: in `BoardQueue::holds`, change `self.holds_by.matches(current)` to `false`.
    #[test]
    fn the_shipped_holds_by_is_orch_and_every_orch_n() {
        let shipped = shipped_board_queue().expect("the seed");
        assert_eq!(
            serde_json::to_value(&shipped.holds_by).expect("JSON"),
            serde_json::json!(["orch", "orch{n}"])
        );
        let names = BoardNames::default();
        let held: Vec<&str> = [
            "orch", "orch1", "orch2", "orch10", "orch02", "fable2", "queue",
        ]
        .into_iter()
        .filter(|name| shipped.holds(&names, name))
        .collect();
        assert_eq!(held, ["orch", "orch1", "orch2", "orch10"]);
        assert_eq!(
            shipped.holds_by.describe(),
            "`orch`, `orch{n}` (orch, orch1, orch2, …)"
        );
    }

    /// A stored bare string is one name, exactly as written: `orch2` does not hold under
    /// `"orch"`, and the row writes back as the same bare string.
    /// Red: in `HoldsBy`'s `visit_str`, change `HoldsBy::one(name)` to
    /// `HoldsBy::patterns([name.to_owned(), format!("{name}{{n}}")])`.
    #[tokio::test]
    async fn a_stored_bare_string_reads_as_one_name_and_writes_back_unchanged() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut row = serde_json::to_value(shipped_board_queue().expect("seed")).expect("JSON");
        row["holds_by"] = serde_json::json!("orch");
        db.setting_set(BOARD_QUEUE_KEY, &row).await.expect("store");
        let read = db.board_queue().await.expect("read").expect("declared");
        assert_eq!(read.holds_by, HoldsBy::one("orch"));
        let names = BoardNames::default();
        assert!(read.holds(&names, "orch"), "the control");
        assert!(!read.holds(&names, "orch2"), "a bare string is no pattern");
        assert_eq!(serde_json::to_value(&read).expect("JSON"), row);
    }

    /// A stored bare string that is no pattern, such as one with a blank, still reads:
    /// a read parses no bare string.
    /// Red: in `HoldsBy`'s `visit_str`, change `HoldsBy::one(name)` to
    /// `HoldsBy::patterns([name])`.
    #[tokio::test]
    async fn a_stored_bare_string_that_is_no_pattern_still_reads() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut row = serde_json::to_value(shipped_board_queue().expect("seed")).expect("JSON");
        row["holds_by"] = serde_json::json!("my orch");
        db.setting_set(BOARD_QUEUE_KEY, &row).await.expect("store");
        let read = db.board_queue().await.expect("read").expect("declared");
        assert!(read.holds(&BoardNames::default(), "my orch"));
    }

    /// A stored list with an entry that is no pattern only a newer build could have
    /// written, so it is refused as a corrupt row.
    /// Red: in `HoldsBy::check_read`, delete the `if let Err(why) = &entry.pattern`
    /// refusal.
    #[tokio::test]
    async fn a_stored_list_with_an_entry_that_is_no_pattern_is_a_corrupt_row() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let mut row = serde_json::to_value(shipped_board_queue().expect("seed")).expect("JSON");
        row["holds_by"] = serde_json::json!(["orch", "my orch"]);
        db.setting_set(BOARD_QUEUE_KEY, &row).await.expect("store");
        let refused = db.board_queue().await.expect_err("refused");
        assert!(matches!(refused, SettingsError::CorruptRow(_)), "{refused}");
        assert!(refused.to_string().contains("entry 2"), "{refused}");
    }

    /// One name is stored as a bare string and anything else as a list, so each value
    /// has one stored form.
    /// Red: in `HoldsBy::patterns`, delete the `return Self::one(only.text.clone());`
    /// branch.
    #[tokio::test]
    async fn one_name_is_stored_as_a_bare_string_and_patterns_as_a_list() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (given, stored) in [
            (serde_json::json!(["orch"]), serde_json::json!("orch")),
            (serde_json::json!("orch"), serde_json::json!("orch")),
            (
                serde_json::json!(["orch", "orch{n}"]),
                serde_json::json!(["orch", "orch{n}"]),
            ),
            (
                serde_json::json!(["orch{n}"]),
                serde_json::json!(["orch{n}"]),
            ),
        ] {
            let mut row = serde_json::to_value(shipped_board_queue().expect("seed")).expect("JSON");
            row["holds_by"] = given.clone();
            let queue: BoardQueue = serde_json::from_value(row).expect("parses");
            queue.check_set(&BoardNames::default()).expect("taken");
            db.setting_set(
                BOARD_QUEUE_KEY,
                &serde_json::to_value(&queue).expect("JSON"),
            )
            .await
            .expect("store");
            let raw = db
                .setting_get(BOARD_QUEUE_KEY)
                .await
                .expect("read")
                .expect("stored");
            assert_eq!(raw.value["holds_by"], stored, "{given}");
        }
    }

    /// Each value a set must refuse is refused with its words, among them one name no serve
    /// can bind; a list that matches no session now is taken, and so is one board name.
    /// Red: in `HoldsBy::check_input`, delete the `holds_by lists {:?} twice` refusal. Also
    /// red: delete the `is no board name a serve can bind` refusal.
    #[test]
    fn a_set_refuses_each_holds_by_its_writer_cannot_have_meant() {
        let key = format!("sk-ant-{}", "a".repeat(24));
        let mut aliases = BoardAliases::default();
        aliases
            .aliases
            .insert("queue".to_owned(), "orch7".to_owned());
        let names = BoardNames::new(aliases, Vec::new());
        for (holds_by, words) in [
            (
                HoldsBy::patterns(Vec::<String>::new()),
                NO_HOLDER.to_owned(),
            ),
            (
                HoldsBy::patterns(["orch", "{type}"]),
                "holds_by entry 2 is not a name pattern: a name pattern takes only the slot \
                 `{n}`"
                    .to_owned(),
            ),
            (
                HoldsBy::one("orch{n}"),
                "holds_by \"orch{n}\" is one name, and a name holds no slot; to give a pattern \
                 write a list: [\"orch{n}\"]"
                    .to_owned(),
            ),
            (
                HoldsBy::one("my orch"),
                "holds_by \"my orch\" is no board name a serve can bind".to_owned(),
            ),
            (
                HoldsBy::patterns(["orch{n}", "orch{n}"]),
                "holds_by lists \"orch{n}\" twice".to_owned(),
            ),
            (
                HoldsBy::patterns(["orch", "orch{n}"]),
                "and writes_as \"queue\" mean one name".to_owned(),
            ),
            (
                HoldsBy::patterns(["orch".to_owned(), key.clone()]),
                "holds_by entry 2 looks like a key (a known key prefix); its text is left out"
                    .to_owned(),
            ),
        ] {
            let queue = queue_held_by(holds_by);
            let refused = queue.check_set(&names).expect_err(&words);
            assert!(
                matches!(refused, SettingsError::InvalidBoardQueue { .. }),
                "{refused:?}"
            );
            assert!(refused.to_string().contains(&words), "{words}: {refused}");
            assert!(!refused.to_string().contains(&key), "{refused}");
        }
        queue_held_by(HoldsBy::patterns(["nobody{n}"]))
            .check_set(&names)
            .expect("a list that matches no session now");
        queue_held_by(HoldsBy::one("lead-2"))
            .check_set(&BoardNames::default())
            .expect("one board name");
    }

    /// An escalation goes to the first entry that names one name, by its current name;
    /// with none, to the matched session seen last, else to the pattern words.
    /// Red: in `BoardQueue::escalation_name`, change `return names.current(first).to_owned();`
    /// to `return self.holds_by.describe();`.
    #[test]
    fn an_escalation_goes_to_one_name_never_to_pattern_text_while_one_is_named() {
        let shipped = shipped_board_queue().expect("the seed");
        let names = bound(vec![
            identity("orch2", "2026-01-02T00:00:00Z"),
            identity("orch3", "2026-01-03T00:00:00Z"),
        ]);
        assert_eq!(shipped.escalation_name(&names), "orch");
        let only = queue_held_by(HoldsBy::patterns(["orch{n}"]));
        assert_eq!(only.escalation_name(&names), "orch3");
        assert_eq!(
            only.escalation_name(&BoardNames::default()),
            "`orch{n}` (orch1, orch2, …)"
        );
    }

    /// The clock writes a time with its trailing zeros cut, so two times within one
    /// second can differ in length and their text order is not their time order. The
    /// session seen last wins by its time; on one instant the name last in order wins;
    /// a time that does not parse never wins over one that does. Each case's older
    /// session has the larger name, so a pick that missed the time would choose it.
    #[test]
    fn an_escalation_goes_to_the_session_seen_last_by_time_not_by_text() {
        let at = |nanos: u32| {
            time::OffsetDateTime::new_utc(
                time::Date::from_calendar_date(2026, time::Month::December, 1).expect("date"),
                time::Time::from_hms_nano(10, 0, 0, nanos).expect("time"),
            )
            .format(&time::format_description::well_known::Rfc3339)
            .expect("format")
        };
        assert!(
            at(123_450_000).ends_with(":00.12345Z"),
            "the clock cuts zeros"
        );
        let queue = queue_held_by(HoldsBy::patterns(["orch{n}"]));
        for (case, older, newer) in [
            (
                "a whole second, then half a second on",
                at(0),
                at(500_000_000),
            ),
            (
                "a microsecond that ends in zero",
                at(123_450_000),
                at(123_457_000),
            ),
            ("one nanosecond apart", at(100), at(101)),
            ("a time that does not parse", "not a time".to_owned(), at(0)),
        ] {
            let names = bound(vec![identity("orch9", &older), identity("orch2", &newer)]);
            assert_eq!(queue.escalation_name(&names), "orch2", "{case}");
        }
        let names = bound(vec![identity("orch2", &at(7)), identity("orch9", &at(7))]);
        assert_eq!(queue.escalation_name(&names), "orch9", "one instant");
    }

    /// Every name that may hold the queue: each entry naming one name, then each bound
    /// session a pattern matches, each once.
    /// Red: in `BoardQueue::holder_names`, change `literals.chain(bound)` to `literals`.
    #[test]
    fn the_holder_names_are_the_named_ones_then_each_matched_session() {
        let shipped = shipped_board_queue().expect("the seed");
        let names = bound(vec![
            identity("orch", "2026-01-01T00:00:00Z"),
            identity("orch2", "2026-01-02T00:00:00Z"),
            identity("fable2", "2026-01-02T00:00:00Z"),
        ]);
        assert_eq!(shipped.holder_names(&names), ["orch", "orch2"]);
    }
}
