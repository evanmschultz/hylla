//! Start components and start profiles: the stored parts of a start line.
//!
//! A component is a named, ordered list of words; a word is literal text and
//! slots. A profile is a name, one text run before the command, and an ordered
//! list of component names, each with its own optional mark. A profile may name
//! one component more than once, and each time keeps its own place and mark.
//!
//! Every write runs its checks in the same `IMMEDIATE` transaction as the
//! write itself, so no rival can slip a change between the check and the row:
//! - a component's words are checked part by part ([`check_words`]);
//! - a profile names only components that exist, and the whole profile passes
//!   [`Template::validate`];
//! - a component change is checked against every profile that names it,
//!   because the program word and the place of the prompt depend on the order
//!   of components;
//! - a component a profile names is not deleted;
//! - every text and every name the caller gives is screened for a key-like
//!   shape before any other check, so no refusal shows a key back.
//!
//! The name is the key, and there is no rename: a new name is a new component.

use std::collections::BTreeMap;

use serde::de::{Error as _, IgnoredAny, MapAccess, Visitor};
use serde::ser::SerializeMap as _;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use thiserror::Error;
use time::OffsetDateTime;

use crate::agent_types::model_fault;
use crate::agent_types::{AgentTypeKey, agent_type_on};
use crate::db::{Query, Row, Transaction, TransactionBehavior, Value};
use crate::key_shape::{KeyRule, key_like};
use crate::launch_call::{CallEditError, CallLayout, CallSaveError, LineEdits, PlaceStamp};
use crate::launcher_arguments::{
    Argument, ArgumentError, Component, Failure, Location, PROGRAMS, Part, Template, Values,
    check_words,
};
use crate::retry::{begin_with_lock_retry, commit_with_lock_retry, count_returned_with_lock_retry};
use crate::util::{self, Listing, list_drained};
use crate::{AgentTypeRow, ProfileName, SealDriverError, SettingsDb, SettingsError};

mod by_key;
mod declaration;
mod edited;
mod project;
mod saved;
mod shipped;

pub use by_key::{StartRowDeclared, StartRowDeleteError};
pub use declaration::{
    START_COMPONENT_KEY_PREFIX, START_PROFILE_KEY_PREFIX, StartRowSet, settings_key_shown,
};
pub use project::{ProjectRowsForgotten, REPO_FILE, RepoFileError, RepoRows, RowHome, StartScope};
use project::{
    USER_SCOPE, found_component, found_profile, project_profiles_reading_user_component,
    type_default,
};
pub(crate) use shipped::{
    START_COMPONENT_SEED_SET, START_PROFILE_SEED_SET, shipped_start_profile_names,
};
pub use shipped::{StartRowsHeldBack, StartRowsSeed};

/// One part of a stored word: literal text, or the name of a slot.
///
/// Stored as exactly one of `{"text": ...}` or `{"slot": ...}`. Anything else
/// is refused when read: a part that could be read two ways is no part.
#[derive(Clone, PartialEq, Eq)]
pub enum StartPart {
    /// Text that stands in the word as it is.
    Text(String),
    /// A slot the start fills in.
    Slot(String),
}

/// Shows the kind and the size, never the content: a word is the user's own
/// text and may hold a secret, and a `Debug` form ends up in logs.
impl std::fmt::Debug for StartPart {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Text(s) => write!(f, "Text(<{} bytes>)", s.len()),
            Self::Slot(s) => write!(f, "Slot(<{} bytes>)", s.len()),
        }
    }
}

/// One word of a component: its parts, joined with nothing between them.
pub type StartWord = Vec<StartPart>;

impl StartPart {
    fn borrowed(&self) -> Part<'_> {
        match self {
            Self::Text(s) => Part::Text(s),
            Self::Slot(s) => Part::Slot(s),
        }
    }
}

impl Serialize for StartPart {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (key, value) = match self {
            Self::Text(s) => ("text", s),
            Self::Slot(s) => ("slot", s),
        };
        let mut map = serializer.serialize_map(Some(1))?;
        map.serialize_entry(key, value)?;
        map.end()
    }
}

/// Reads a part entry by entry, so a second entry is refused even when it
/// repeats the first key, which a map would fold into one.
struct PartVisitor;

const ONE_PART: &str = "a part holds exactly one of \"text\" or \"slot\"";

impl<'de> Visitor<'de> for PartVisitor {
    type Value = StartPart;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(ONE_PART)
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<StartPart, A::Error> {
        let Some(key) = map.next_key::<String>()? else {
            return Err(A::Error::custom(ONE_PART));
        };
        let value: serde_json::Value = map.next_value()?;
        if map.next_key::<IgnoredAny>()?.is_some() {
            return Err(A::Error::custom(ONE_PART));
        }
        let serde_json::Value::String(value) = value else {
            return Err(A::Error::custom(format!("part {key:?} is not a string")));
        };
        match key.as_str() {
            "text" => Ok(StartPart::Text(value)),
            "slot" => Ok(StartPart::Slot(value)),
            _ => Err(A::Error::custom(format!(
                "a part is \"text\" or \"slot\", not {key:?}"
            ))),
        }
    }
}

impl<'de> Deserialize<'de> for StartPart {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(PartVisitor)
    }
}

/// One `start_components` row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartComponent {
    /// The row's uuid, stable across updates.
    pub uuid: String,
    /// The declared name, the row's key.
    pub name: ProfileName,
    /// The words, in order, exactly as saved.
    pub words: Vec<StartWord>,
    /// First write (UTC).
    pub created_at: OffsetDateTime,
    /// Last write (UTC).
    pub updated_at: OffsetDateTime,
}

/// One place in a profile: the component that stands there and whether the
/// start may leave it out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StartEntry {
    /// The component's name.
    pub component: ProfileName,
    /// Whether the start leaves this place out when a slot in it has no value.
    pub optional: bool,
}

/// One `start_profiles` row.
#[derive(Clone, PartialEq, Eq)]
pub struct StartProfile {
    /// The row's uuid, stable across updates.
    pub uuid: String,
    /// The declared name, the row's key.
    pub name: ProfileName,
    /// The `NAME=value` words that stand before the program word on the
    /// line, as written: they take no slot, so no value is ever put into
    /// shell text.
    pub before: String,
    /// The components, in launch order; one may stand more than once.
    pub components: Vec<StartEntry>,
    /// The model that fills the `{model}` slot when the launch gives none, before the agent
    /// type's own; empty names none.
    pub model: String,
    /// First write (UTC).
    pub created_at: OffsetDateTime,
    /// Last write (UTC).
    pub updated_at: OffsetDateTime,
}

/// Shows the size of the before text, never the text: it is the user's own
/// shell text and may hold a secret.
impl std::fmt::Debug for StartProfile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StartProfile")
            .field("uuid", &self.uuid)
            .field("name", &self.name)
            .field("before", &format_args!("<{} bytes>", self.before.len()))
            .field("components", &self.components)
            .field("model", &self.model)
            .field("created_at", &self.created_at)
            .field("updated_at", &self.updated_at)
            .finish()
    }
}

/// Why a whole profile cannot make a start line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProfileFault {
    /// The text before the command is not empty and not `NAME=value` words
    /// joined by single spaces, as [`Template::validate`] spells them.
    BeforeText,
    /// The first place does not hold the program word `claude` or `codex` as
    /// literal text, alone or after wrapper words that are plain program names:
    /// it is missing, optional, has no words, holds a slot or another word
    /// before its program word, or names another program. `component` is the
    /// first place's component, if there is one.
    Program {
        /// The component in the first place.
        component: Option<ProfileName>,
        /// The literal word of a required first place where its program word goes wrong: the
        /// first word after its leading wrapper words, or the last of them when no word
        /// follows; `None` when the place has no words.
        word: Option<String>,
    },
    /// A word holds the first prompt with no literal `--` before it, is no
    /// `--flag=` word, and is not the last word of the line right after the
    /// value of a flag listed as taking one value for the line's program.
    PromptPosition {
        /// The component that holds the word.
        component: ProfileName,
        /// The word's index in that component.
        word: usize,
    },
    /// A component uses a slot that is not a known slot.
    UnknownSlot {
        /// The component that uses it.
        component: ProfileName,
        /// The slot's name.
        slot: String,
    },
    /// A component's text holds a NUL byte.
    Nul {
        /// The component that holds it.
        component: ProfileName,
    },
    /// The start line would pass its size limit.
    TooLong,
    /// The text before the command looks like a key value.
    BeforeKeyLike {
        /// The shape it matched.
        rule: KeyRule,
    },
    /// A component's text, or one of its slot names, looks like a key value.
    KeyLike {
        /// The component that holds it.
        component: ProfileName,
        /// The shape it matched.
        rule: KeyRule,
    },
}

impl ProfileFault {
    /// The names and spellings this fault shows.
    fn texts(&self) -> Vec<&str> {
        match self {
            Self::Program { component, word } => component
                .iter()
                .map(ProfileName::as_str)
                .chain(word.as_deref())
                .collect(),
            Self::PromptPosition { component, .. }
            | Self::Nul { component }
            | Self::KeyLike { component, .. } => vec![component.as_str()],
            Self::UnknownSlot { component, slot } => vec![component.as_str(), slot],
            Self::BeforeText | Self::TooLong | Self::BeforeKeyLike { .. } => Vec::new(),
        }
    }

    /// Which rule this fault breaks, with no stored text.
    #[must_use]
    pub fn kind(&self) -> ProfileFaultKind {
        match self {
            Self::BeforeText => ProfileFaultKind::BeforeText,
            Self::Program { .. } => ProfileFaultKind::Program,
            Self::PromptPosition { .. } => ProfileFaultKind::PromptPosition,
            Self::UnknownSlot { .. } => ProfileFaultKind::UnknownSlot,
            Self::Nul { .. } => ProfileFaultKind::Nul,
            Self::TooLong => ProfileFaultKind::TooLong,
            Self::BeforeKeyLike { .. } => ProfileFaultKind::BeforeKeyLike,
            Self::KeyLike { .. } => ProfileFaultKind::KeyLike,
        }
    }
}

/// Which rule a profile breaks: a [`ProfileFault`] with no stored text, so a log line can
/// show it whole.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileFaultKind {
    /// See [`ProfileFault::BeforeText`].
    BeforeText,
    /// See [`ProfileFault::Program`].
    Program,
    /// See [`ProfileFault::PromptPosition`].
    PromptPosition,
    /// See [`ProfileFault::UnknownSlot`].
    UnknownSlot,
    /// See [`ProfileFault::Nul`].
    Nul,
    /// See [`ProfileFault::TooLong`].
    TooLong,
    /// See [`ProfileFault::BeforeKeyLike`].
    BeforeKeyLike,
    /// See [`ProfileFault::KeyLike`].
    KeyLike,
}

impl ProfileFaultKind {
    /// The rule in plain words.
    #[must_use]
    pub fn rule(self) -> &'static str {
        match self {
            Self::BeforeText => "the text before the command is not plain NAME=value words",
            Self::Program => {
                "its program word is not \"claude\" or \"codex\", alone or after wrapper words \
                 that are plain program names"
            }
            Self::PromptPosition => {
                "its first prompt has no \"--\" before it and does not follow the value of a \
                 flag known to take one value"
            }
            Self::UnknownSlot => "a component uses a slot that is not a known slot",
            Self::Nul => "a component holds a NUL byte",
            Self::TooLong => "its start line would be too long",
            Self::BeforeKeyLike => "the text before the command looks like a key value",
            Self::KeyLike => "a component holds a text that looks like a key value",
        }
    }
}

/// Where the program word may stand in the first component: the words before it.
const PROGRAM_PLACE: &str = "alone or after wrapper words that are plain program names";

/// The programs a start profile may run, quoted and joined by "or".
fn allowed_programs() -> String {
    PROGRAMS
        .iter()
        .map(|program| format!("{program:?}"))
        .collect::<Vec<_>>()
        .join(" or ")
}

impl std::fmt::Display for ProfileFault {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BeforeText => f.write_str(
                "the text before the command must be empty or NAME=value words joined by single \
                 spaces, each value made of letters, digits and _ . / : , + @ -, and may start \
                 with $HOME",
            ),
            Self::Program {
                component: None, ..
            } => write!(
                f,
                "it names no component, so it has no program word; a start profile runs {}, \
                 {PROGRAM_PLACE}",
                allowed_programs()
            ),
            Self::Program {
                component: Some(c),
                word: Some(word),
            } => write!(
                f,
                "the program word of its first component {:?} is missing or wrong at \
                 {word:?}; a start profile runs only {}, written exactly so, {PROGRAM_PLACE}",
                c.as_str(),
                allowed_programs()
            ),
            Self::Program {
                component: Some(c),
                word: None,
            } => write!(
                f,
                "its first component {:?} must be required and hold the program word {}, as \
                 plain text with no slot, {PROGRAM_PLACE}",
                c.as_str(),
                allowed_programs()
            ),
            Self::PromptPosition { component, word } => write!(
                f,
                "word {word} of component {:?} holds the first prompt with no \"--\" before \
                 it, is no --flag= word, and is not the last word of the line right after the \
                 value of a flag known to take one value for its program; put a \"--\" word \
                 before the prompt",
                component.as_str()
            ),
            Self::UnknownSlot { component, slot } => write!(
                f,
                "component {:?} uses slot {slot:?}, which is not a known slot",
                component.as_str()
            ),
            Self::Nul { component } => {
                write!(f, "component {:?} holds a NUL byte", component.as_str())
            }
            Self::TooLong => f.write_str("its start line would be too long"),
            Self::BeforeKeyLike { rule } => write!(
                f,
                "the text before the command looks like a key value ({rule}); keys do not go \
                 into a start line"
            ),
            Self::KeyLike { component, rule } => write!(
                f,
                "component {:?} holds a text that looks like a key value ({rule}); keys do not \
                 go into a start line",
                component.as_str()
            ),
        }
    }
}

/// Why a start component or start profile call failed.
#[derive(Debug, Error)]
pub enum StartRowsError {
    /// No component of this name.
    #[error("no start component named {:?}", .name.as_str())]
    ComponentNotFound {
        /// The name looked up.
        name: ProfileName,
    },
    /// A create used a component name already taken.
    #[error("a start component named {:?} already exists", .name.as_str())]
    ComponentExists {
        /// The name the create used.
        name: ProfileName,
    },
    /// No profile of this name.
    #[error("no start profile named {:?}", .name.as_str())]
    ProfileNotFound {
        /// The name looked up.
        name: ProfileName,
    },
    /// A create used a profile name already taken.
    #[error("a start profile named {:?} already exists", .name.as_str())]
    ProfileExists {
        /// The name the create used.
        name: ProfileName,
    },
    /// A component's words use a slot that is not a known slot.
    #[error(
        "start component {:?} uses slot {slot:?}, which is not a known slot",
        .component.as_str()
    )]
    UnknownSlot {
        /// The component being written.
        component: ProfileName,
        /// The slot's name, as written.
        slot: String,
    },
    /// A component's text holds a NUL byte.
    #[error("start component {:?} holds a NUL byte", .component.as_str())]
    Nul {
        /// The component being written.
        component: ProfileName,
    },
    /// A component's text, or one of its slot names, looks like a key value.
    #[error(
        "start component {:?} holds a text that looks like a key value ({rule}); keys do not go \
         into a start line",
        .component.as_str()
    )]
    KeyLike {
        /// The component being written.
        component: ProfileName,
        /// The shape it matched.
        rule: KeyRule,
    },
    /// A name the caller gave looks like a key value. The name is not shown.
    #[error("a name looks like a key value ({rule}); keys do not go into a start line")]
    KeyLikeName {
        /// The shape it matched.
        rule: KeyRule,
    },
    /// The refusal of a write would have shown a stored name that looks like a
    /// key value. The name is not shown, and nothing was written.
    #[error(
        "the change is refused, and a stored name its reason would show looks like a key \
         value ({rule}); the name is not shown"
    )]
    StoredKeyLikeName {
        /// The shape it matched.
        rule: KeyRule,
    },
    /// A profile names components that do not exist.
    #[error(
        "start profile {:?} names components that do not exist: {}",
        .profile.as_str(),
        quoted(.missing)
    )]
    UnknownComponents {
        /// The profile being written.
        profile: ProfileName,
        /// Every missing component, once each, in list order.
        missing: Vec<ProfileName>,
    },
    /// The profile cannot make a start line.
    #[error("start profile {:?} cannot start: {fault}", .profile.as_str())]
    Profile {
        /// The profile being written.
        profile: ProfileName,
        /// What is wrong with it.
        fault: ProfileFault,
    },
    /// A component a profile names cannot be deleted.
    #[error(
        "start component {:?} is named by {}; take it out of them first",
        .component.as_str(),
        naming_profiles(.profiles, .project_profiles)
    )]
    NamedByProfiles {
        /// The component the delete targeted.
        component: ProfileName,
        /// Every profile of the rows the delete changes naming it, ascending.
        profiles: Vec<ProfileName>,
        /// Every profile of a project that reads the row the delete removes, by project and
        /// name, ascending.
        project_profiles: Vec<(String, ProfileName)>,
    },
    /// A component change would leave a profile that names it unable to start.
    #[error(
        "the change to start component {:?} would break start profile {:?}: {fault}",
        .component.as_str(),
        .profile.as_str()
    )]
    BreaksProfile {
        /// The component being written.
        component: ProfileName,
        /// The first profile, by name, the change would break.
        profile: ProfileName,
        /// What would be wrong with that profile.
        fault: ProfileFault,
    },
    /// A reset found a component of the shipped name that Hylla did not write:
    /// it is the user's own, and a reset would overwrite it.
    #[error(
        "start component {:?} is your own, not the one Hylla ships; remove it first to take \
         the shipped one",
        .name.as_str()
    )]
    ComponentIsYours {
        /// The shipped name.
        name: ProfileName,
    },
    /// A reset found a profile of the shipped name that Hylla did not write.
    #[error(
        "start profile {:?} is your own, not the one Hylla ships; remove it first to take \
         the shipped one",
        .name.as_str()
    )]
    ProfileIsYours {
        /// The shipped name.
        name: ProfileName,
    },
    /// A reset of a shipped profile names a component that is deleted or is
    /// the user's own. A reset never brings back a component on its own.
    #[error(
        "start profile {:?} names start component {:?}, which is deleted or is not the one \
         Hylla ships; reset that component first",
        .profile.as_str(),
        .component.as_str()
    )]
    ResetNeedsComponent {
        /// The profile being reset.
        profile: ProfileName,
        /// The first component it names that is not ready.
        component: ProfileName,
    },
    /// The values given do not fill a stored profile: a required value is
    /// missing, a value is too long or holds a NUL byte, the line passes its
    /// size limit, or a first prompt with no `--` before it starts with a
    /// dash. No value is shown.
    #[error("start profile {:?} cannot be filled: {reason}", .profile.as_str())]
    Unfilled {
        /// The profile being filled.
        profile: ProfileName,
        /// Where the fill stopped and why.
        reason: ArgumentError,
    },
    /// A start component's or start profile's declaration, or a name in it or in its key, as
    /// a caller typed it, is not one: not JSON of the one shape a declaration takes, or no row
    /// name. No key-like text is shown.
    #[error("start {row} declaration refused: {reason}")]
    Declaration {
        /// The kind of row: `component` or `profile`.
        row: &'static str,
        /// What is wrong.
        reason: String,
    },
    /// A launch's change to its start line does not fit the profile it reads: it names a place
    /// or a word the profile does not have, or unsets a name the before text does not set.
    #[error("this launch's change to its start line is refused: {0}")]
    Edit(#[from] CallEditError),
    /// A launch's save of its edited call is refused: a name is taken and `--replace` was not
    /// given, or a save names a place the edited line does not keep.
    #[error("this launch's save is refused: {0}")]
    Save(#[from] CallSaveError),
    /// A start profile's default model is no model name.
    #[error("start profile {:?} model {reason}", .profile.as_str())]
    Model {
        /// The profile being written.
        profile: ProfileName,
        /// Which part of the model rule it broke.
        reason: &'static str,
    },
    /// Storage, reconstruction or contention failure.
    #[error(transparent)]
    Storage(#[from] SettingsError),
}

/// Where one entry of a filled start line came from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LineSource {
    /// The profile's before text.
    Before,
    /// The component at this place of the profile.
    Component(ProfileName),
}

/// One entry of a filled start line with the row that put it there, so each
/// word of the call traces back to a saved row a person can read and edit.
#[derive(Clone, PartialEq, Eq)]
pub struct LineWord {
    /// The before text, or the component whose words made this word.
    pub source: LineSource,
    /// The before text as written, or one whole filled word.
    pub text: String,
    /// Whether this launch's own call changed this word: its model, a `--set` or `--unset`
    /// of the before text, a component it put in or swapped, or a word it gave.
    pub changed: bool,
}

/// Shows the source and the size, never the text: a filled word may hold a
/// value such as the first prompt, and a `Debug` form ends up in logs.
impl std::fmt::Debug for LineWord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LineWord")
            .field("source", &self.source)
            .field("text", &format_args!("<{} bytes>", self.text.len()))
            .field("changed", &self.changed)
            .finish()
    }
}

/// One row of a launch's call as a person edits it: a place of the edited line, or a place
/// the call's `--drop` took out, which no word of the line shows.
#[derive(Clone, PartialEq, Eq)]
pub struct CallRow {
    /// The component that stands at the row.
    pub component: ProfileName,
    /// Where that component was found.
    pub home: RowHome,
    /// The place of the start profile as stored, counted from one; `None` for a row an
    /// `--add` put in.
    pub place: Option<usize>,
    /// The `--add` that put the row in, counted from zero in the order the call gives them;
    /// `None` for a place of the start profile.
    pub added: Option<usize>,
    /// The component the start profile names at the place, when a `--use` put another in.
    pub swapped_from: Option<ProfileName>,
    /// Whether a `--drop` took the place out for this launch.
    pub dropped: bool,
    /// Whether a `--word` gave one of the row's words.
    pub words_given: bool,
    /// Each word of the component, with every `--word` given in place, before the line is
    /// filled: a slot shows as its name in braces.
    pub words: Vec<CallRowWord>,
}

/// One word of a [`CallRow`].
#[derive(Clone, PartialEq, Eq)]
pub struct CallRowWord {
    /// The word as a person reads it: its text, each slot as its name in braces.
    pub text: String,
    /// Whether this launch's own call changed this word.
    pub changed: bool,
}

/// Shows the names, the marks and the count of words, never their text: a word given for one
/// launch may hold a value, and a `Debug` form ends up in logs.
impl std::fmt::Debug for CallRow {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallRow")
            .field("component", &self.component)
            .field("home", &self.home)
            .field("place", &self.place)
            .field("added", &self.added)
            .field("swapped_from", &self.swapped_from)
            .field("dropped", &self.dropped)
            .field("words_given", &self.words_given)
            .field("words", &self.words.len())
            .finish()
    }
}

/// Shows whether the word changed, never its text, as [`CallRow`] does.
impl std::fmt::Debug for CallRowWord {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CallRowWord")
            .field("text", &format_args!("<{} bytes>", self.text.len()))
            .field("changed", &self.changed)
            .finish()
    }
}

/// The start line an agent type's start profile makes, with the type it was
/// read with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentTypeStartLine {
    /// The type, as stored when the line was read.
    pub agent_type: AgentTypeRow,
    /// The start profile the line was made from: the one the caller asked for, else the
    /// type's own in the project the line was read for.
    pub profile: ProfileName,
    /// Where the start profile was found.
    pub profile_home: RowHome,
    /// The start profile the type starts with in the project the line was read for, and where
    /// that choice is set: the project's rows, the repository file, or the type itself.
    /// `None` when none names one.
    pub type_profile: Option<(ProfileName, RowHome)>,
    /// Each component the line's places hold, once each, in line order, with where it was
    /// found.
    pub component_homes: Vec<(ProfileName, RowHome)>,
    /// The project the line was read for, by its key ([`StartScope::project_key`]); `None` for
    /// the user's rows alone.
    pub project: Option<String>,
    /// The project's repository file, when it has one.
    pub repo_file: Option<std::path::PathBuf>,
    /// Every word of the line, as [`SettingsDb::start_line`] gives them.
    pub words: Vec<LineWord>,
    /// How many words of the line after the before text are wrapper words. The
    /// first of them is the file a launch starts; the rest of the line is what
    /// it hands that file. 0 when the program word stands first.
    pub wrappers: usize,
    /// The index in `words` where a caller's extra words may be put so the
    /// first prompt still stands where the prompt-position rule allows it:
    /// the first word of what guards the prompt. That is the literal `--`
    /// before it; else the listed one-value flag whose value it follows; else
    /// the prompt word itself. Not the prompt's own index: a prompt guarded by
    /// a flag stands only right after that flag's value. `None` when no word
    /// of the filled line holds the prompt.
    pub extra_at: Option<usize>,
    /// Whether the profile has a place for the first prompt, a `{prompt}`
    /// slot, whether or not a prompt was given.
    pub has_prompt_place: bool,
    /// Whether the profile has a `{board_config}` slot.
    pub uses_board_config: bool,
    /// What the launch's place changes count against: the profile's places as stored, before
    /// the launch's changes, then each component its `--use` and `--add` changes put in.
    pub layout: CallLayout,
    /// What the launch's own call took out of the stored line, so no word of `words` shows
    /// it: the before text it emptied, then each place it dropped, in the profile's order.
    pub taken_out: Vec<TakenOut>,
    /// The rows a person edits the call by, in line order: each place of the line, and each
    /// place the call dropped where it stood.
    pub rows: Vec<CallRow>,
    /// The index in `rows` of the row a caller's extra words go before, as `extra_at` places
    /// them; `None` puts them after the last row.
    pub extra_row: Option<usize>,
}

/// A part of the stored line that one launch's call took out whole.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TakenOut {
    /// The before text: every name it set is unset.
    Before,
    /// A place a `--drop` took out.
    Place {
        /// The place, counted from one in the profile's order.
        place: usize,
        /// The component that stood there.
        component: ProfileName,
    },
}

/// Why an agent type gives no start line.
#[derive(Debug, Error)]
pub enum AgentTypeStartLineError {
    /// No agent type has the id.
    #[error("no agent type has id {id:?}")]
    UnknownId {
        /// The id asked for.
        id: String,
    },
    /// No agent type has the name.
    #[error("no agent type is named {name:?}")]
    UnknownName {
        /// The name asked for.
        name: String,
    },
    /// The type names no start profile: no launcher starts it.
    #[error("agent type {name:?} names no start profile, so it has no start line")]
    NoStartProfile {
        /// The type's name.
        name: String,
    },
    /// The start profile needs a model, and neither the caller, the profile nor the type gives
    /// one.
    #[error("agent type {name:?} has no model; set it with hylla_admin_agent_type_upsert")]
    NoModel {
        /// The type's name.
        name: String,
    },
    /// The start profile is not stored, cannot make a start line, or the
    /// values do not fill it, in the store's own words; or storage failed.
    #[error(transparent)]
    Line(Box<StartRowsError>),
}

impl From<StartRowsError> for AgentTypeStartLineError {
    fn from(err: StartRowsError) -> Self {
        Self::Line(Box::new(err))
    }
}

impl From<SettingsError> for AgentTypeStartLineError {
    fn from(err: SettingsError) -> Self {
        Self::Line(Box::new(StartRowsError::Storage(err)))
    }
}

fn quoted(names: &[ProfileName]) -> String {
    names
        .iter()
        .map(|n| format!("{:?}", n.as_str()))
        .collect::<Vec<_>>()
        .join(", ")
}

/// The profiles a refused delete names: those of the rows it changes, then each profile of a
/// project with its project.
fn naming_profiles(profiles: &[ProfileName], project_profiles: &[(String, ProfileName)]) -> String {
    let mut parts = Vec::new();
    if !profiles.is_empty() {
        parts.push(format!("start profiles {}", quoted(profiles)));
    }
    for (project, profile) in project_profiles {
        parts.push(format!(
            "start profile {:?} of project {project}",
            profile.as_str()
        ));
    }
    parts.join(" and ")
}

/// The stored shape of one profile place.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredEntry {
    component: String,
    optional: bool,
}

/// The one shape a component's declaration takes: the seed file's, the repository file's, and
/// what a person sets and reads back. `deny_unknown_fields`, so a misspelled key is refused
/// rather than dropped.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ComponentDeclaration {
    words: Vec<StartWord>,
}

/// The one shape a profile's declaration takes: the seed file's, and what a person sets and
/// reads back. `deny_unknown_fields` here and in each place, so a misspelled key is refused
/// rather than dropped.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ProfileDeclaration {
    before_text: String,
    components: Vec<StoredEntry>,
    /// The default model; left out, the profile names none.
    #[serde(default)]
    model: String,
}

/// The words of each component a profile names, by name.
type Loaded = BTreeMap<ProfileName, Vec<StartWord>>;

/// One profile place with its component's words, ready to check.
struct Resolved<'a> {
    component: &'a ProfileName,
    optional: bool,
    words: &'a [StartWord],
}

const COMPONENT_COLUMNS: &str = "uuid, name, words, created_at, updated_at";
const PROFILE_COLUMNS: &str = "uuid, name, before_text, components, created_at, updated_at, model";

fn words_json(words: &[StartWord]) -> Result<String, SettingsError> {
    Ok(serde_json::to_string(words)?)
}

/// A profile's places in the shape the store writes them.
fn stored_entries(entries: &[StartEntry]) -> Vec<StoredEntry> {
    entries
        .iter()
        .map(|e| StoredEntry {
            component: e.component.as_str().to_owned(),
            optional: e.optional,
        })
        .collect()
}

fn entries_json(entries: &[StartEntry]) -> Result<String, SettingsError> {
    Ok(serde_json::to_string(&stored_entries(entries))?)
}

/// A row that does not read, named by its stored name. A stored name is the
/// user's text too, so one that looks like a key value is not shown.
fn corrupt(table: &str, row: &str, what: &str) -> SettingsError {
    if key_like(row).is_some() {
        return SettingsError::CorruptRow(format!(
            "{table} row whose name looks like a key value: {what}"
        ));
    }
    SettingsError::CorruptRow(format!("{table} row {row:?}: {what}"))
}

/// No row of this name. The name is the caller's text, so a name that looks
/// like a key value is not shown back.
fn component_not_found(name: &ProfileName) -> StartRowsError {
    match key_like(name.as_str()) {
        Some(rule) => StartRowsError::KeyLikeName { rule },
        None => StartRowsError::ComponentNotFound { name: name.clone() },
    }
}

/// As [`component_not_found`], for a profile.
fn profile_not_found(name: &ProfileName) -> StartRowsError {
    match key_like(name.as_str()) {
        Some(rule) => StartRowsError::KeyLikeName { rule },
        None => StartRowsError::ProfileNotFound { name: name.clone() },
    }
}

/// Refuses to build a refusal out of stored names when one of them looks like
/// a key value: a row saved before names were screened, or written by hand,
/// can hold one, and a refusal shows the names it carries.
fn screen_stored<'a>(texts: impl IntoIterator<Item = &'a str>) -> Result<(), StartRowsError> {
    match texts.into_iter().find_map(key_like) {
        Some(rule) => Err(StartRowsError::StoredKeyLikeName { rule }),
        None => Ok(()),
    }
}

/// Where a stored text stops reading. The reader's own message is left out:
/// it can quote the stored text.
fn unread(e: &serde_json::Error) -> String {
    format!(
        "{:?} error at line {}, column {}",
        e.classify(),
        e.line(),
        e.column()
    )
}

fn decode_words(row: &str, raw: &str) -> Result<Vec<StartWord>, SettingsError> {
    serde_json::from_str(raw).map_err(|e| {
        corrupt(
            "start_components",
            row,
            &format!("words do not read: {}", unread(&e)),
        )
    })
}

fn decode_entries(row: &str, raw: &str) -> Result<Vec<StartEntry>, SettingsError> {
    let stored: Vec<StoredEntry> = serde_json::from_str(raw).map_err(|e| {
        corrupt(
            "start_profiles",
            row,
            &format!("components do not read: {}", unread(&e)),
        )
    })?;
    stored
        .into_iter()
        .map(|e| {
            Ok(StartEntry {
                component: stored_name(&e.component)
                    .ok_or_else(|| corrupt("start_profiles", row, "unusable component name"))?,
                optional: e.optional,
            })
        })
        .collect()
}

/// A stored name reads only when it is already in the form the store writes,
/// because the SQL lookups compare the stored bytes.
fn stored_name(raw: &str) -> Option<ProfileName> {
    ProfileName::parse(raw)
        .ok()
        .filter(|name| name.as_str() == raw)
}

fn parse_name(table: &str, raw: &str) -> Result<ProfileName, SettingsError> {
    stored_name(raw).ok_or_else(|| corrupt(table, raw, "unusable name"))
}

fn row_to_component(row: &Row) -> Result<StartComponent, SettingsError> {
    let uuid: String = row.get(0).seal()?;
    let name: String = row.get(1).seal()?;
    let words: String = row.get(2).seal()?;
    let created_at: String = row.get(3).seal()?;
    let updated_at: String = row.get(4).seal()?;
    Ok(StartComponent {
        uuid,
        words: decode_words(&name, &words)?,
        name: parse_name("start_components", &name)?,
        created_at: util::parse_rfc3339(&created_at)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

fn row_to_profile(row: &Row) -> Result<StartProfile, SettingsError> {
    let uuid: String = row.get(0).seal()?;
    let name: String = row.get(1).seal()?;
    let before: String = row.get(2).seal()?;
    let components: String = row.get(3).seal()?;
    let created_at: String = row.get(4).seal()?;
    let updated_at: String = row.get(5).seal()?;
    let model: String = row.get(6).seal()?;
    Ok(StartProfile {
        uuid,
        components: decode_entries(&name, &components)?,
        name: parse_name("start_profiles", &name)?,
        before,
        model,
        created_at: util::parse_rfc3339(&created_at)?,
        updated_at: util::parse_rfc3339(&updated_at)?,
    })
}

/// The component row as stored, read in the caller's transaction, so a write
/// answers with the row it wrote whatever a later writer does.
fn component_row(tx: &Transaction, name: &ProfileName) -> Result<StartComponent, StartRowsError> {
    let mut rows = tx
        .query(
            &format!("SELECT {COMPONENT_COLUMNS} FROM start_components WHERE name = ?1"),
            [Value::Text(name.as_str().to_owned())],
        )
        .seal()?;
    match rows.next() {
        Some(row) => Ok(row_to_component(&row)?),
        None => Err(component_not_found(name)),
    }
}

/// The row a replace overwrites, or `None` when it does not read: a replace repairs such a
/// row, so it stays reachable.
fn replaced_row<T>(read: Result<T, StartRowsError>) -> Result<Option<T>, StartRowsError> {
    match read {
        Ok(row) => Ok(Some(row)),
        Err(StartRowsError::Storage(SettingsError::CorruptRow(_))) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The profile row as stored, read in the caller's transaction.
fn profile_row(tx: &Transaction, name: &ProfileName) -> Result<StartProfile, StartRowsError> {
    let mut rows = tx
        .query(
            &format!("SELECT {PROFILE_COLUMNS} FROM start_profiles WHERE name = ?1"),
            [Value::Text(name.as_str().to_owned())],
        )
        .seal()?;
    match rows.next() {
        Some(row) => Ok(row_to_profile(&row)?),
        None => Err(profile_not_found(name)),
    }
}

/// Writes `model` as the default model of the stored profile `name`, in the caller's
/// transaction.
fn set_profile_model(
    tx: &Transaction,
    name: &ProfileName,
    model: String,
    now: String,
) -> Result<(), SettingsError> {
    tx.execute(
        "UPDATE start_profiles SET model = ?2, updated_at = ?3 WHERE name = ?1",
        [
            Value::Text(name.as_str().to_owned()),
            Value::Text(model),
            Value::Text(now),
        ],
    )
    .seal()?;
    Ok(())
}

/// What the place changes of `edits` count against, read in the caller's transaction: each
/// place of `profile` as stored, then each component a `--use` and then an `--add` of
/// `edits` puts in, in the order given, each with when its component was last written. A
/// `--word` counts words of the component that stands at its place, so a change to a component
/// put in changes the layout as a change to a profile's own does. A component no row has stands
/// with no time.
fn layout_of(
    tx: &Transaction,
    scope: &StartScope,
    profile: &StartProfile,
    edits: &LineEdits,
) -> Result<CallLayout, SettingsError> {
    let put_in = edits.uses.iter().chain(&edits.adds).map(|(_, name)| name);
    let named = profile.components.iter().map(|entry| &entry.component);
    let mut places =
        Vec::with_capacity(profile.components.len() + edits.uses.len() + edits.adds.len());
    for component in named.chain(put_in) {
        let updated_at = found_component(tx, scope, component)?
            .map(|found| found.stamp)
            .unwrap_or_default();
        places.push(PlaceStamp {
            component: component.as_str().to_owned(),
            updated_at,
        });
    }
    Ok(CallLayout(places))
}

/// A component's stored words, read in the caller's transaction.
fn stored_words(
    tx: &Transaction,
    name: &ProfileName,
) -> Result<Option<Vec<StartWord>>, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT words FROM start_components WHERE name = ?1",
            [Value::Text(name.as_str().to_owned())],
        )
        .seal()?;
    match rows.next() {
        Some(row) => {
            let raw: String = row.get(0).seal()?;
            Ok(Some(decode_words(name.as_str(), &raw)?))
        }
        None => Ok(None),
    }
}

/// Whether a component row exists, whatever its words hold, so a row that no
/// longer reads can still be replaced or deleted.
fn component_present(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM start_components WHERE name = ?1",
            [Value::Text(name.as_str().to_owned())],
        )
        .seal()?;
    Ok(rows.next().is_some())
}

fn profile_present(tx: &Transaction, name: &ProfileName) -> Result<bool, SettingsError> {
    start_profile_declared_on(tx, name.as_str())
}

/// Whether a start profile named exactly `name` exists, read in the caller's
/// transaction. A name not in the form the store writes matches none.
pub(crate) fn start_profile_declared_on(
    tx: &Transaction,
    name: &str,
) -> Result<bool, SettingsError> {
    let mut rows = tx
        .query(
            "SELECT 1 FROM start_profiles WHERE name = ?1",
            [Value::Text(name.to_owned())],
        )
        .seal()?;
    Ok(rows.next().is_some())
}

/// Every profile naming `component`, once each, ascending by name, with its
/// before text and places. A profile whose list holds a place that is no
/// object is returned too, so its decode reports the row as corrupt instead of
/// the JSON functions failing on it.
fn profiles_naming(
    tx: &Transaction,
    component: &ProfileName,
) -> Result<Vec<(ProfileName, String, Vec<StartEntry>)>, SettingsError> {
    let rows = tx
        .query(
            "SELECT p.name, p.before_text, p.components FROM start_profiles p
             WHERE EXISTS (SELECT 1 FROM json_each(p.components) c
                           WHERE CASE WHEN c.type = 'object'
                                      THEN json_extract(c.value, '$.component') = ?1
                                      ELSE 1 END)
             ORDER BY p.name",
            [Value::Text(component.as_str().to_owned())],
        )
        .seal()?;
    let mut out = Vec::new();
    for row in rows {
        let name: String = row.get(0).seal()?;
        let before: String = row.get(1).seal()?;
        let components: String = row.get(2).seal()?;
        let entries = decode_entries(&name, &components)?;
        out.push((parse_name("start_profiles", &name)?, before, entries));
    }
    Ok(out)
}

/// The words of every component `entries` names, each as `scope` finds it, with `changed`
/// read in place of its row. `Err` holds every missing name, once each, in list order.
fn load_words_in(
    tx: &Transaction,
    scope: &StartScope,
    entries: &[StartEntry],
    changed: Option<(&ProfileName, &[StartWord])>,
) -> Result<Result<Loaded, Vec<ProfileName>>, SettingsError> {
    let mut found = BTreeMap::new();
    let mut missing = Vec::new();
    for entry in entries {
        let name = &entry.component;
        if found.contains_key(name) || missing.contains(name) {
            continue;
        }
        let words = match changed {
            Some((changed, words)) if changed == name => Some(words.to_vec()),
            _ => found_component(tx, scope, name)?.map(|found| found.words),
        };
        match words {
            Some(words) => {
                found.insert(name.clone(), words);
            }
            None => missing.push(name.clone()),
        }
    }
    Ok(if missing.is_empty() {
        Ok(found)
    } else {
        Err(missing)
    })
}

/// Checks a whole profile as the start line would see it. `Ok(None)` means
/// it can start.
fn profile_fault(
    before: &str,
    entries: &[StartEntry],
    words: &Loaded,
) -> Result<Option<ProfileFault>, SettingsError> {
    let resolved = entries
        .iter()
        .map(|e| {
            let words = words.get(&e.component).ok_or_else(|| {
                corrupt(
                    "start_components",
                    e.component.as_str(),
                    "was not loaded for its profile",
                )
            })?;
            Ok(Resolved {
                component: &e.component,
                optional: e.optional,
                words,
            })
        })
        .collect::<Result<Vec<_>, SettingsError>>()?;
    resolved_fault(before, &resolved)
}

/// The parts of each word of each place, borrowed from `resolved`.
fn place_parts<'a>(resolved: &[Resolved<'a>]) -> Vec<Vec<Vec<Part<'a>>>> {
    resolved
        .iter()
        .map(|r| {
            r.words
                .iter()
                .map(|w| w.iter().map(StartPart::borrowed).collect())
                .collect()
        })
        .collect()
}

/// Checks the places `resolved`, in order, after the before text `before`, as the start line
/// would see them. `Ok(None)` means they can start.
fn resolved_fault(
    before: &str,
    resolved: &[Resolved<'_>],
) -> Result<Option<ProfileFault>, SettingsError> {
    let parts = place_parts(resolved);
    let arguments: Vec<Vec<Argument<'_>>> = parts
        .iter()
        .map(|c| c.iter().map(Vec::as_slice).collect())
        .collect();
    let components: Vec<Component<'_>> = resolved
        .iter()
        .zip(&arguments)
        .map(|(r, words)| Component {
            optional: r.optional,
            words,
        })
        .collect();
    let template = Template {
        before,
        components: &components,
    };
    match template.validate() {
        Ok(()) => Ok(None),
        Err(e) => fault_of(e, resolved, template.leading_wrappers()).map(Some),
    }
}

/// The literal text of the word of a required first place where its program word goes wrong:
/// the word after its `wrappers` leading wrapper words, or the last of them when no word follows.
fn program_text(resolved: &[Resolved<'_>], wrappers: usize) -> Option<String> {
    let first = resolved.first().filter(|r| !r.optional)?;
    first
        .words
        .get(wrappers)
        .or_else(|| wrappers.checked_sub(1).and_then(|w| first.words.get(w)))?
        .iter()
        .map(|part| match part {
            StartPart::Text(text) => Some(text.as_str()),
            StartPart::Slot(_) => None,
        })
        .collect()
}

fn fault_of(
    e: ArgumentError,
    resolved: &[Resolved<'_>],
    wrappers: usize,
) -> Result<ProfileFault, SettingsError> {
    let component = |c: usize| resolved.get(c).map(|r| r.component.clone());
    let fault = match (e.failure, e.location) {
        (Failure::KeyLike(rule), Location::Before) => Some(ProfileFault::BeforeKeyLike { rule }),
        (Failure::KeyLike(rule), Location::Part(c, _, _)) => {
            component(c).map(|component| ProfileFault::KeyLike { component, rule })
        }
        (Failure::SetupText | Failure::Nul, Location::Before) => Some(ProfileFault::BeforeText),
        (Failure::Program, _) => Some(ProfileFault::Program {
            component: component(0),
            word: program_text(resolved, wrappers),
        }),
        (Failure::PromptPosition, Location::Argument(c, word)) => {
            component(c).map(|component| ProfileFault::PromptPosition { component, word })
        }
        (Failure::UnknownSlot, Location::Part(c, w, p)) => {
            let slot = resolved
                .get(c)
                .and_then(|r| r.words.get(w))
                .and_then(|word| word.get(p));
            match (component(c), slot) {
                (Some(component), Some(StartPart::Slot(slot))) => Some(ProfileFault::UnknownSlot {
                    component,
                    slot: slot.clone(),
                }),
                _ => None,
            }
        }
        (Failure::Nul, Location::Part(c, _, _)) => {
            component(c).map(|component| ProfileFault::Nul { component })
        }
        (Failure::TotalSize, _) => Some(ProfileFault::TooLong),
        _ => None,
    };
    fault.ok_or_else(|| {
        SettingsError::CorruptRow(format!("the start line check answered {e} out of place"))
    })
}

/// A filled start line, with what [`AgentTypeStartLine`] tells of it.
struct FilledLine {
    words: Vec<LineWord>,
    wrappers: usize,
    extra_at: Option<usize>,
    /// The index of the place whose word is at `extra_at`.
    extra_place: Option<usize>,
    has_prompt_place: bool,
    uses_board_config: bool,
}

/// Fills `profile` with `values` from the component words in `words`: the
/// before text first when it is not empty, then each filled word, each named
/// by the row it came from.
fn filled_line(
    profile: &StartProfile,
    words: &Loaded,
    values: &Values<'_>,
) -> Result<FilledLine, StartRowsError> {
    fill_edited(&profile.name, &edited::unedited(profile, words)?, values)
}

/// Fills the edited `line` of the profile `profile` with `values`, as [`filled_line`] fills a
/// stored one, after the same checks; each word says whether the launch's own call changed it.
fn fill_edited(
    profile: &ProfileName,
    line: &edited::EditedLine,
    values: &Values<'_>,
) -> Result<FilledLine, StartRowsError> {
    let resolved = line.resolved();
    if let Some(fault) = resolved_fault(&line.before, &resolved)? {
        screen_stored(fault.texts())?;
        return Err(StartRowsError::Profile {
            profile: profile.clone(),
            fault,
        });
    }
    let parts = place_parts(&resolved);
    let arguments: Vec<Vec<Argument<'_>>> = parts
        .iter()
        .map(|c| c.iter().map(Vec::as_slice).collect())
        .collect();
    let places: Vec<Component<'_>> = resolved
        .iter()
        .zip(&arguments)
        .map(|(r, words)| Component {
            optional: r.optional,
            words,
        })
        .collect();
    let template = Template {
        before: &line.before,
        components: &places,
    };
    let filled = template
        .fill(values)
        .map_err(|reason| StartRowsError::Unfilled {
            profile: profile.clone(),
            reason,
        })?;
    let mut out = Vec::with_capacity(filled.words.len() + 1);
    if !line.before.is_empty() {
        out.push(LineWord {
            source: LineSource::Before,
            text: line.before.clone(),
            changed: line.before_changed,
        });
    }
    let extra_at = filled.extra_at.map(|at| at + out.len());
    // A fill keeps or leaves out a whole place, so the words of one place come in order.
    let mut next = vec![0usize; line.places.len()];
    let mut extra_place = None;
    for (at, text) in filled.words {
        let (Some(place), Some(word)) = (line.places.get(at), next.get_mut(at)) else {
            return Err(corrupt(
                "start_profiles",
                profile.as_str(),
                "filled a place it does not hold",
            )
            .into());
        };
        let changed = line.changed(place, *word);
        *word += 1;
        if extra_at == Some(out.len()) {
            extra_place = Some(at);
        }
        out.push(LineWord {
            source: LineSource::Component(place.component.clone()),
            text,
            changed,
        });
    }
    Ok(FilledLine {
        words: out,
        wrappers: filled.wrappers,
        extra_at,
        extra_place,
        has_prompt_place: template.holds_slot("prompt"),
        uses_board_config: template.holds_slot("board_config"),
    })
}

/// Whether `reason` is a required `{model}` slot of the edited `line` that the fill had no
/// value for.
fn missing_model(line: &edited::EditedLine, reason: &ArgumentError) -> bool {
    let Location::Part(place, word, part) = reason.location else {
        return false;
    };
    reason.failure == Failure::Missing
        && line
            .places
            .get(place)
            .and_then(|place| place.words.get(word))
            .and_then(|stored| stored.get(part))
            .is_some_and(|stored| matches!(stored, StartPart::Slot(slot) if slot == "model"))
}

/// The profile `name` and the stored words of every component it names, read
/// in the caller's transaction.
fn profile_with_words(
    tx: &Transaction,
    name: &ProfileName,
) -> Result<(StartProfile, Loaded), StartRowsError> {
    profile_with_words_in(tx, &USER_SCOPE, name).map(|(profile, words, _)| (profile, words))
}

/// As [`profile_with_words`], the profile and each component found as `scope` finds them,
/// with where the profile was found. A profile of the project's rows or the repository file
/// that names a component found nowhere is [`StartRowsError::UnknownComponents`]: nothing
/// guards those names against a delete or an edit of the file.
fn profile_with_words_in(
    tx: &Transaction,
    scope: &StartScope,
    name: &ProfileName,
) -> Result<(StartProfile, Loaded, RowHome), StartRowsError> {
    let Some((profile, home)) = found_profile(tx, scope, name)? else {
        return Err(profile_not_found(name));
    };
    let words = load_words_in(tx, scope, &profile.components, None)?.map_err(|missing| {
        if home == RowHome::User {
            stored_names_missing(&profile.name, &missing)
        } else {
            StartRowsError::UnknownComponents {
                profile: profile.name.clone(),
                missing,
            }
        }
    })?;
    Ok((profile, words, home))
}

/// Checks a component's words on their own, naming the slot from the words.
fn check_component(name: &ProfileName, words: &[StartWord]) -> Result<(), StartRowsError> {
    let parts: Vec<Vec<Part<'_>>> = words
        .iter()
        .map(|w| w.iter().map(StartPart::borrowed).collect())
        .collect();
    let arguments: Vec<Argument<'_>> = parts.iter().map(Vec::as_slice).collect();
    let Err(e) = check_words(&arguments) else {
        return Ok(());
    };
    let slot = match e.location {
        Location::Part(_, w, p) => words.get(w).and_then(|word| word.get(p)),
        _ => None,
    };
    match (e.failure, slot) {
        (Failure::KeyLike(rule), _) => Err(StartRowsError::KeyLike {
            component: name.clone(),
            rule,
        }),
        (Failure::UnknownSlot, Some(StartPart::Slot(slot))) => Err(StartRowsError::UnknownSlot {
            component: name.clone(),
            slot: slot.clone(),
        }),
        (Failure::Nul, Some(StartPart::Text(_))) => Err(StartRowsError::Nul {
            component: name.clone(),
        }),
        _ => Err(SettingsError::CorruptRow(format!(
            "the word check answered {e} out of place for start component {:?}",
            name.as_str()
        ))
        .into()),
    }
}

/// Refuses a name the caller gave that looks like a key value. It runs before
/// any check that can answer with a name, and reads nothing.
fn screen_names<'a>(
    names: impl IntoIterator<Item = &'a ProfileName>,
) -> Result<(), StartRowsError> {
    for name in names {
        if let Some(rule) = key_like(name.as_str()) {
            return Err(StartRowsError::KeyLikeName { rule });
        }
    }
    Ok(())
}

/// The profile's own name and every component name it lists.
fn profile_names<'a>(
    name: &'a ProfileName,
    entries: &'a [StartEntry],
) -> impl Iterator<Item = &'a ProfileName> {
    std::iter::once(name).chain(entries.iter().map(|e| &e.component))
}

/// A stored profile that names a component no row holds: the delete guard
/// keeps this from happening through the store.
fn stored_names_missing(profile: &ProfileName, missing: &[ProfileName]) -> StartRowsError {
    let names = std::iter::once(profile)
        .chain(missing)
        .map(ProfileName::as_str);
    if let Err(refusal) = screen_stored(names) {
        return refusal;
    }
    SettingsError::CorruptRow(format!(
        "start_profiles row {:?} names missing components {}",
        profile.as_str(),
        quoted(missing)
    ))
    .into()
}

/// Writes a new component row in the caller's transaction. The caller has
/// checked it.
fn insert_component(
    tx: &Transaction,
    name: &ProfileName,
    words: &[StartWord],
    now: String,
) -> Result<(), SettingsError> {
    tx.execute(
        "INSERT INTO start_components (name, words, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?3)",
        [
            Value::Text(name.as_str().to_owned()),
            Value::Text(words_json(words)?),
            Value::Text(now),
        ],
    )
    .seal()?;
    Ok(())
}

/// Replaces a stored component's words in the caller's transaction, keeping
/// its uuid and `created_at`.
fn replace_component(
    tx: &Transaction,
    name: &ProfileName,
    words: &[StartWord],
    now: String,
) -> Result<(), SettingsError> {
    tx.execute(
        "UPDATE start_components SET words = ?2, updated_at = ?3 WHERE name = ?1",
        [
            Value::Text(name.as_str().to_owned()),
            Value::Text(words_json(words)?),
            Value::Text(now),
        ],
    )
    .seal()?;
    Ok(())
}

/// Removes a component row in the caller's transaction.
fn remove_component(tx: &Transaction, name: &ProfileName) -> Result<(), SettingsError> {
    tx.execute(
        "DELETE FROM start_components WHERE name = ?1",
        [Value::Text(name.as_str().to_owned())],
    )
    .seal()?;
    Ok(())
}

/// Deletes the start component `name` in the caller's transaction, or refuses when a profile
/// names it: one of the user's, or one of a project's that reads this row. `Ok(false)` means
/// none was stored. The caller commits.
fn delete_component_in(tx: &Transaction, name: ProfileName) -> Result<bool, StartRowsError> {
    if !component_present(tx, &name)? {
        return Ok(false);
    }
    let profiles: Vec<ProfileName> = profiles_naming(tx, &name)?
        .into_iter()
        .map(|(profile, _, _)| profile)
        .collect();
    let project_profiles = project_profiles_reading(tx, &name)?;
    if !profiles.is_empty() || !project_profiles.is_empty() {
        let shown = std::iter::once(&name)
            .chain(&profiles)
            .chain(project_profiles.iter().map(|(_, profile)| profile));
        screen_stored(shown.map(ProfileName::as_str))?;
        return Err(StartRowsError::NamedByProfiles {
            component: name,
            profiles,
            project_profiles,
        });
    }
    remove_component(tx, &name)?;
    Ok(true)
}

/// Writes a new profile row in the caller's transaction. The caller has
/// checked it.
fn insert_profile(
    tx: &Transaction,
    name: &ProfileName,
    before: String,
    components: &[StartEntry],
    now: String,
) -> Result<(), SettingsError> {
    tx.execute(
        "INSERT INTO start_profiles
             (name, before_text, components, created_at, updated_at)
         VALUES (?1, ?2, ?3, ?4, ?4)",
        [
            Value::Text(name.as_str().to_owned()),
            Value::Text(before),
            Value::Text(entries_json(components)?),
            Value::Text(now),
        ],
    )
    .seal()?;
    Ok(())
}

/// Replaces a stored profile's before text and places in the caller's
/// transaction, keeping its uuid and `created_at`.
fn replace_profile(
    tx: &Transaction,
    name: &ProfileName,
    before: String,
    components: &[StartEntry],
    now: String,
) -> Result<(), SettingsError> {
    tx.execute(
        "UPDATE start_profiles
            SET before_text = ?2, components = ?3, updated_at = ?4
          WHERE name = ?1",
        [
            Value::Text(name.as_str().to_owned()),
            Value::Text(before),
            Value::Text(entries_json(components)?),
            Value::Text(now),
        ],
    )
    .seal()?;
    Ok(())
}

/// Removes a profile row in the caller's transaction.
fn remove_profile(tx: &Transaction, name: &ProfileName) -> Result<(), SettingsError> {
    tx.execute(
        "DELETE FROM start_profiles WHERE name = ?1",
        [Value::Text(name.as_str().to_owned())],
    )
    .seal()?;
    Ok(())
}

/// What would be wrong with a stored profile, with `changed` read in place of
/// that component's stored row. `None` means it can start.
fn naming_profile_fault(
    tx: &Transaction,
    changed: Option<(&ProfileName, &[StartWord])>,
    profile: &ProfileName,
    before: &str,
    entries: &[StartEntry],
) -> Result<Option<ProfileFault>, StartRowsError> {
    naming_profile_fault_in(tx, &USER_SCOPE, changed, profile, before, entries)
}

/// As [`naming_profile_fault`], each component found as `scope` finds it.
fn naming_profile_fault_in(
    tx: &Transaction,
    scope: &StartScope,
    changed: Option<(&ProfileName, &[StartWord])>,
    profile: &ProfileName,
    before: &str,
    entries: &[StartEntry],
) -> Result<Option<ProfileFault>, StartRowsError> {
    let loaded = load_words_in(tx, scope, entries, changed)?
        .map_err(|missing| stored_names_missing(profile, &missing))?;
    Ok(profile_fault(before, entries, &loaded)?)
}

/// The refusal of a change to `component` that would leave `profile` unable
/// to start. A stored name it would show that looks like a key value is not
/// shown.
fn breaks_profile(
    component: &ProfileName,
    profile: ProfileName,
    fault: ProfileFault,
) -> StartRowsError {
    if let Err(refusal) = screen_stored(std::iter::once(profile.as_str()).chain(fault.texts())) {
        return refusal;
    }
    StartRowsError::BreaksProfile {
        component: component.clone(),
        profile,
        fault,
    }
}

/// Refuses a change to `component` that leaves `profile`, which names it,
/// unable to start. `words` stands in for the component's stored row when the
/// change is not written yet.
fn check_naming_profile(
    tx: &Transaction,
    component: &ProfileName,
    words: Option<&[StartWord]>,
    profile: ProfileName,
    before: &str,
    entries: &[StartEntry],
) -> Result<(), StartRowsError> {
    check_naming_profile_in(tx, &USER_SCOPE, component, words, profile, before, entries)
}

/// Refuses a change to the user's component `component` that leaves a profile of a project
/// unable to start: a project profile that names it, in a project with no component of that
/// name of its own, reads the user's row. `words` stands in for that row when the change is
/// not written yet.
fn check_project_profiles_reading(
    tx: &Transaction,
    component: &ProfileName,
    words: Option<&[StartWord]>,
) -> Result<(), StartRowsError> {
    for (project, profile, before, entries) in
        project_profiles_reading_user_component(tx, component)?
    {
        let reads = StartScope::project(project, RepoRows::default());
        check_naming_profile_in(tx, &reads, component, words, profile, &before, &entries)?;
    }
    Ok(())
}

/// Every profile of a project that reads the user's component `component`, by project and
/// name.
fn project_profiles_reading(
    tx: &Transaction,
    component: &ProfileName,
) -> Result<Vec<(String, ProfileName)>, StartRowsError> {
    Ok(project_profiles_reading_user_component(tx, component)?
        .into_iter()
        .map(|(project, profile, _, _)| (project, profile))
        .collect())
}

/// As [`check_naming_profile`], each component found as `scope` finds it.
fn check_naming_profile_in(
    tx: &Transaction,
    scope: &StartScope,
    component: &ProfileName,
    words: Option<&[StartWord]>,
    profile: ProfileName,
    before: &str,
    entries: &[StartEntry],
) -> Result<(), StartRowsError> {
    let changed = words.map(|words| (component, words));
    match naming_profile_fault_in(tx, scope, changed, &profile, before, entries)? {
        None => Ok(()),
        Some(fault) => Err(breaks_profile(component, profile, fault)),
    }
}

/// Refuses a default model of the profile `profile` that is no model name.
fn check_profile_model(profile: &ProfileName, model: &str) -> Result<(), StartRowsError> {
    match model_fault(model) {
        Some(reason) => Err(StartRowsError::Model {
            profile: profile.clone(),
            reason,
        }),
        None => Ok(()),
    }
}

/// Refuses a profile that names a missing component or cannot start.
fn check_profile(
    tx: &Transaction,
    profile: &ProfileName,
    before: &str,
    entries: &[StartEntry],
) -> Result<(), StartRowsError> {
    check_profile_in(tx, &USER_SCOPE, profile, before, entries)
}

/// As [`check_profile`], each component found as `scope` finds it.
fn check_profile_in(
    tx: &Transaction,
    scope: &StartScope,
    profile: &ProfileName,
    before: &str,
    entries: &[StartEntry],
) -> Result<(), StartRowsError> {
    let words = load_words_in(tx, scope, entries, None)?.map_err(|missing| {
        StartRowsError::UnknownComponents {
            profile: profile.clone(),
            missing,
        }
    })?;
    match profile_fault(before, entries, &words)? {
        None => Ok(()),
        Some(fault) => Err(StartRowsError::Profile {
            profile: profile.clone(),
            fault,
        }),
    }
}

impl SettingsDb {
    /// Changes only the named type's start profile, after checking the stored launch line.
    ///
    /// # Errors
    /// A malformed patch, an unknown type or profile, an unusable line, or a storage error.
    pub async fn agent_type_settings_set(
        &self,
        name: &str,
        patch: &str,
    ) -> Result<serde_json::Value, StartRowsError> {
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Patch {
            start_profile: String,
        }
        let patch: Patch =
            serde_json::from_str(patch).map_err(|_| StartRowsError::Declaration {
                row: "profile",
                reason: "give only start_profile as a string".to_owned(),
            })?;
        let profile = declaration::row_name(declaration::Row::Profile, &patch.start_profile)?;
        self.write_type_profile(name, Some(profile)).await
    }

    /// Restores the shipped profile by type name. An exact shipped ID keeps its whole-row reset.
    ///
    /// # Errors
    /// An unknown type, a custom type without a shipped profile, or the write's own refusal.
    pub async fn agent_type_settings_reset(&self, name: &str) -> Result<(), StartRowsError> {
        if crate::agent_types::shipped_type_profile(name)?.is_some() {
            self.agent_type_reset_to_shipped(name).await?;
        } else {
            self.write_type_profile(name, None).await?;
        }
        Ok(())
    }

    async fn write_type_profile(
        &self,
        name: &str,
        requested: Option<ProfileName>,
    ) -> Result<serde_json::Value, StartRowsError> {
        let name = name.to_owned();
        self.conn().with_conn(move |conn| {
            let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
            let mut row = agent_type_on(&tx, AgentTypeKey::Name(&name))?
                .ok_or_else(|| SettingsError::AgentTypeNotFound { id: name.clone() })?;
            let profile = match requested {
                Some(profile) => profile,
                None => {
                    let shipped = crate::agent_types::shipped_type_profile(&row.id)?.ok_or_else(|| {
                        StartRowsError::Declaration {
                            row: "profile",
                            reason: format!("this type has no shipped start profile; use hylla \
                                settings set agent_types/{name} '{{\"start_profile\":\"…\"}}' instead"),
                        }
                    })?;
                    declaration::row_name(declaration::Row::Profile, &shipped)?
                }
            };
            let (stored, words) = profile_with_words(&tx, &profile)?;
            if let Some(fault) = profile_fault(&stored.before, &stored.components, &words)? {
                return Err(StartRowsError::Profile { profile, fault });
            }
            if stored.model.is_empty()
                && row.declaration.model.is_empty()
                && stored.components.iter().filter(|entry| !entry.optional).any(|entry| {
                    words[&entry.component].iter().flatten().any(|part| {
                        matches!(part, StartPart::Slot(slot) if slot == "model")
                    })
                })
            {
                return Err(StartRowsError::Declaration {
                    row: "profile",
                    reason: "the start line needs a model, and neither the profile nor the agent type names one".to_owned(),
                });
            }
            row.declaration.profile = profile.as_str().to_owned();
            crate::agent_types::write_declaration(&tx, Some(&row.id), &row.declaration, util::now_rfc3339()?)?;
            commit_with_lock_retry(tx)?;
            Ok(serde_json::json!({"start_profile": profile.as_str()}))
        }).await
    }
}

/// The agent type read, the start profile its line is made from, and the profile the type
/// starts with in the scope read with where that is set.
type TypeAndProfile = (AgentTypeRow, ProfileName, Option<(ProfileName, RowHome)>);

/// The agent type `key` finds, read in the caller's transaction, the start profile its
/// line is made from, and the profile the type starts with in `scope` with where that is set.
/// The line's profile is `given` when it is given, else the type's own in `scope`: the
/// project's choice, then the repository file's, then the one the type names. A type default
/// that does not read refuses only a line that would use it.
fn type_and_profile(
    tx: &Transaction,
    scope: &StartScope,
    key: AgentTypeKey<'_>,
    given: Option<ProfileName>,
) -> Result<TypeAndProfile, AgentTypeStartLineError> {
    let Some(row) = agent_type_on(tx, key)? else {
        return Err(match key {
            AgentTypeKey::Id(id) => AgentTypeStartLineError::UnknownId { id: id.to_owned() },
            AgentTypeKey::Name(name) => AgentTypeStartLineError::UnknownName {
                name: name.to_owned(),
            },
        });
    };
    let own = type_default(tx, scope, &row);
    match given {
        Some(name) => Ok((row, name, own.ok().flatten())),
        None => match own? {
            Some((name, home)) => Ok((row, name.clone(), Some((name, home)))),
            None => Err(AgentTypeStartLineError::NoStartProfile {
                name: row.declaration.name,
            }),
        },
    }
}

impl SettingsDb {
    /// Stores a new start component.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`], [`StartRowsError::ComponentExists`],
    /// [`StartRowsError::KeyLike`], [`StartRowsError::UnknownSlot`],
    /// [`StartRowsError::Nul`], or storage failures.
    pub async fn start_component_create(
        &self,
        name: &ProfileName,
        words: &[StartWord],
    ) -> Result<StartComponent, StartRowsError> {
        screen_names([name])?;
        let now = util::now_rfc3339()?;
        let (created, words) = (name.clone(), words.to_vec());
        self.conn()
            .with_conn(move |conn| {
                let name = &created;
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if component_present(&tx, name)? {
                    return Err(StartRowsError::ComponentExists { name: name.clone() });
                }
                check_component(name, &words)?;
                insert_component(&tx, name, &words, now)?;
                let row = component_row(&tx, name)?;
                commit_with_lock_retry(tx)?;
                Ok(row)
            })
            .await
    }

    /// Fetches one start component.
    ///
    /// # Errors
    /// [`StartRowsError::ComponentNotFound`], or reconstruction/driver failures.
    pub async fn start_component_get(
        &self,
        name: &ProfileName,
    ) -> Result<StartComponent, StartRowsError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {COMPONENT_COLUMNS} FROM start_components WHERE name = ?1"),
                [Value::Text(name.as_str().to_owned())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(row_to_component(&row)?),
            None => Err(component_not_found(name)),
        }
    }

    /// Lists every start component, ascending by name. An explicit `limit` is
    /// truncation and is REPORTED.
    ///
    /// # Errors
    /// Contention past the budget, reconstruction, or driver failures.
    pub async fn start_component_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<StartComponent>, SettingsError> {
        list_drained(
            self.conn(),
            &format!("SELECT {COMPONENT_COLUMNS} FROM start_components ORDER BY name"),
            limit,
            row_to_component,
        )
        .await
    }

    /// Replaces a start component's words, keeping its uuid and `created_at`.
    /// Every profile that names it is checked with the new words first: the user's, and each
    /// project's that reads this row.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`], [`StartRowsError::ComponentNotFound`],
    /// [`StartRowsError::KeyLike`], [`StartRowsError::UnknownSlot`],
    /// [`StartRowsError::Nul`], [`StartRowsError::BreaksProfile`] naming the
    /// first broken profile by name, or storage failures.
    pub async fn start_component_update(
        &self,
        name: &ProfileName,
        words: &[StartWord],
    ) -> Result<StartComponent, StartRowsError> {
        let (_, stored) = self.start_component_replace(name, words).await?;
        Ok(stored)
    }

    /// As [`Self::start_component_update`], and gives the row as it was before the write
    /// too, read in the same transaction (`None` when it does not read), then the row as
    /// stored.
    async fn start_component_replace(
        &self,
        name: &ProfileName,
        words: &[StartWord],
    ) -> Result<(Option<StartComponent>, StartComponent), StartRowsError> {
        screen_names([name])?;
        let now = util::now_rfc3339()?;
        let (updated, words) = (name.clone(), words.to_vec());
        self.conn()
            .with_conn(move |conn| {
                let name = &updated;
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if !component_present(&tx, name)? {
                    return Err(component_not_found(name));
                }
                let previous = replaced_row(component_row(&tx, name))?;
                check_component(name, &words)?;
                let changed = Some(words.as_slice());
                for (profile, before, entries) in profiles_naming(&tx, name)? {
                    check_naming_profile(&tx, name, changed, profile, &before, &entries)?;
                }
                check_project_profiles_reading(&tx, name, changed)?;
                replace_component(&tx, name, &words, now)?;
                let row = component_row(&tx, name)?;
                commit_with_lock_retry(tx)?;
                Ok((previous, row))
            })
            .await
    }

    /// Deletes a start component, or refuses when a profile names it: one of the user's, or
    /// one of a project's that reads this row. `Ok(false)` means none was stored.
    ///
    /// # Errors
    /// [`StartRowsError::NamedByProfiles`], or storage failures.
    pub async fn start_component_delete(&self, name: &ProfileName) -> Result<bool, StartRowsError> {
        let name = name.clone();
        self.conn()
            .with_conn(move |conn| {
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                let removed = delete_component_in(&tx, name)?;
                if removed {
                    commit_with_lock_retry(tx)?;
                }
                Ok(removed)
            })
            .await
    }

    /// Stores a new start profile.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`], [`StartRowsError::ProfileExists`],
    /// [`StartRowsError::UnknownComponents`], [`StartRowsError::Profile`], or
    /// storage failures.
    pub async fn start_profile_create(
        &self,
        name: &ProfileName,
        before: &str,
        components: &[StartEntry],
    ) -> Result<StartProfile, StartRowsError> {
        self.start_profile_create_with(name, before, components, None)
            .await
    }

    /// As [`Self::start_profile_create`], with the default model `model` written in the same
    /// transaction when it is given. The caller has checked the model.
    async fn start_profile_create_with(
        &self,
        name: &ProfileName,
        before: &str,
        components: &[StartEntry],
        model: Option<&str>,
    ) -> Result<StartProfile, StartRowsError> {
        screen_names(profile_names(name, components))?;
        let now = util::now_rfc3339()?;
        let (created, before, components) = (name.clone(), before.to_owned(), components.to_vec());
        let model = model.map(str::to_owned);
        self.conn()
            .with_conn(move |conn| {
                let name = &created;
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if profile_present(&tx, name)? {
                    return Err(StartRowsError::ProfileExists { name: name.clone() });
                }
                check_profile(&tx, name, &before, &components)?;
                insert_profile(&tx, name, before, &components, now.clone())?;
                if let Some(model) = model {
                    set_profile_model(&tx, name, model, now)?;
                }
                let row = profile_row(&tx, name)?;
                commit_with_lock_retry(tx)?;
                Ok(row)
            })
            .await
    }

    /// Fetches one start profile.
    ///
    /// # Errors
    /// [`StartRowsError::ProfileNotFound`], or reconstruction/driver failures.
    pub async fn start_profile_get(
        &self,
        name: &ProfileName,
    ) -> Result<StartProfile, StartRowsError> {
        let mut rows = self
            .conn()
            .query(
                &format!("SELECT {PROFILE_COLUMNS} FROM start_profiles WHERE name = ?1"),
                [Value::Text(name.as_str().to_owned())],
            )
            .await
            .seal()?;
        match rows.next() {
            Some(row) => Ok(row_to_profile(&row)?),
            None => Err(profile_not_found(name)),
        }
    }

    /// Fetches one start profile as `scope` finds it, with where it was found: the project's
    /// rows, then the repository file, then the user's rows.
    ///
    /// # Errors
    /// [`StartRowsError::ProfileNotFound`] when none of them holds it, or
    /// reconstruction/driver failures.
    pub async fn start_profile_get_in(
        &self,
        scope: &StartScope,
        name: &ProfileName,
    ) -> Result<(StartProfile, RowHome), StartRowsError> {
        let (scope, asked) = (scope.clone(), name.clone());
        let found = self
            .conn()
            .with_read(move |conn| -> Result<_, StartRowsError> {
                let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred).seal()?;
                let found = found_profile(&tx, &scope, &asked)?;
                tx.rollback().seal()?;
                Ok(found)
            })
            .await?;
        found.ok_or_else(|| profile_not_found(name))
    }

    /// Lists every start profile, ascending by name. An explicit `limit` is
    /// truncation and is REPORTED.
    ///
    /// # Errors
    /// Contention past the budget, reconstruction, or driver failures.
    pub async fn start_profile_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<StartProfile>, SettingsError> {
        list_drained(
            self.conn(),
            &format!("SELECT {PROFILE_COLUMNS} FROM start_profiles ORDER BY name"),
            limit,
            row_to_profile,
        )
        .await
    }

    /// Replaces a start profile's before text and places, keeping its uuid and
    /// `created_at`.
    ///
    /// # Errors
    /// [`StartRowsError::KeyLikeName`], [`StartRowsError::ProfileNotFound`],
    /// [`StartRowsError::UnknownComponents`], [`StartRowsError::Profile`], or
    /// storage failures.
    pub async fn start_profile_update(
        &self,
        name: &ProfileName,
        before: &str,
        components: &[StartEntry],
    ) -> Result<StartProfile, StartRowsError> {
        let (_, stored) = self
            .start_profile_update_with(name, before, components, None)
            .await?;
        Ok(stored)
    }

    /// As [`Self::start_profile_update`], with the default model `model` written in the same
    /// transaction when it is given. The caller has checked the model. Gives the row as it
    /// was before the write, read in the same transaction (`None` when it does not read),
    /// then the row as stored.
    async fn start_profile_update_with(
        &self,
        name: &ProfileName,
        before: &str,
        components: &[StartEntry],
        model: Option<&str>,
    ) -> Result<(Option<StartProfile>, StartProfile), StartRowsError> {
        screen_names(profile_names(name, components))?;
        let now = util::now_rfc3339()?;
        let (updated, before, components) = (name.clone(), before.to_owned(), components.to_vec());
        let model = model.map(str::to_owned);
        self.conn()
            .with_conn(move |conn| {
                let name = &updated;
                let tx = begin_with_lock_retry(conn, TransactionBehavior::Immediate, |_| ())?;
                if !profile_present(&tx, name)? {
                    return Err(profile_not_found(name));
                }
                let previous = replaced_row(profile_row(&tx, name))?;
                check_profile(&tx, name, &before, &components)?;
                replace_profile(&tx, name, before, &components, now.clone())?;
                if let Some(model) = model {
                    set_profile_model(&tx, name, model, now)?;
                }
                let row = profile_row(&tx, name)?;
                commit_with_lock_retry(tx)?;
                Ok((previous, row))
            })
            .await
    }

    /// The line start profile `name` makes with `values`, read from its stored
    /// rows in one read: the before text first, when it is not empty, then
    /// every word of every place that stays, each named by the row it came
    /// from. Only the before text is shell text; every other entry is one
    /// whole word, and a value only ever fills a word.
    ///
    /// # Errors
    /// [`StartRowsError::ProfileNotFound`]; [`StartRowsError::Unfilled`] when
    /// `values` do not fill the profile; [`StartRowsError::Profile`] when the
    /// stored rows cannot make a start line; [`StartRowsError::StoredKeyLikeName`]
    /// when that refusal would show a key-like stored name; storage failures.
    pub async fn start_line(
        &self,
        name: &ProfileName,
        values: &Values<'_>,
    ) -> Result<Vec<LineWord>, StartRowsError> {
        let read = name.clone();
        let (profile, words) = self
            .conn()
            .with_read(move |conn| -> Result<_, StartRowsError> {
                let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred).seal()?;
                let read = profile_with_words(&tx, &read)?;
                tx.rollback().seal()?;
                Ok(read)
            })
            .await?;
        filled_line(&profile, &words, values).map(|line| line.words)
    }

    /// The line the start profile of the agent type `key` names makes with
    /// `values`, as [`Self::start_line`] makes it. The type, its profile and
    /// the profile's components are read in one read, so the line is the one
    /// the type named at that moment. The `type` and `type_id` slots take the
    /// name and id of the type read, whatever `values` holds for them, so the
    /// line never names a type other than the one it was read for. The `model` slot takes
    /// the model `values` gives, else the type's own model when it is not empty.
    ///
    /// # Errors
    /// [`AgentTypeStartLineError::UnknownId`] or
    /// [`AgentTypeStartLineError::UnknownName`] when no type matches `key`;
    /// [`AgentTypeStartLineError::NoStartProfile`] for a type whose profile
    /// is empty; [`AgentTypeStartLineError::NoModel`] when the profile needs a model
    /// and neither `values` nor the type gives one;
    /// [`AgentTypeStartLineError::Line`] carrying every refusal of
    /// [`Self::start_line`], [`StartRowsError::ProfileNotFound`] for a profile
    /// that was deleted after the type named it, and storage failures.
    pub async fn agent_type_start_line(
        &self,
        key: AgentTypeKey<'_>,
        values: &Values<'_>,
    ) -> Result<AgentTypeStartLine, AgentTypeStartLineError> {
        let none = LineEdits::default();
        self.agent_type_start_line_with(key, values, None, &none)
            .await
    }

    /// As [`Self::agent_type_start_line`], with the start profile `profile` in place of the
    /// type's own when it is given, and one launch's `edits` applied to it. The type, the
    /// given profile, its components and every component the edits put in are read in the
    /// same one read. A given profile is used whatever the type names, an empty profile too:
    /// the caller asked for it by name.
    ///
    /// The edits change only this line, never a stored row. An `--add` component stands as
    /// required; a `--use` component keeps its place's mark. After every edit the whole line is checked again by each rule a
    /// stored profile meets: the program word and its wrappers, the before text, the key
    /// screen and the place of the first prompt. The `model` slot takes, in order, the edits'
    /// model, the model `values` gives, the profile's default model, and the type's own. Each
    /// word of the line says whether the edits changed it: the before text a `--set` or
    /// `--unset` changed, every word of a component a `--use` or `--add` put in, a word a
    /// `--word` gave, and a word that holds the `{model}` slot when the edits name a model.
    ///
    /// # Errors
    /// As [`Self::agent_type_start_line`]; a given profile that is not stored is
    /// [`StartRowsError::ProfileNotFound`] naming it, and an edit that does not fit the
    /// profile is [`StartRowsError::Edit`], or [`StartRowsError::ComponentNotFound`] for a
    /// component no row has, each inside [`AgentTypeStartLineError::Line`]. A line the edits
    /// leave unable to start is [`StartRowsError::Profile`] naming the fault.
    pub async fn agent_type_start_line_with(
        &self,
        key: AgentTypeKey<'_>,
        values: &Values<'_>,
        profile: Option<&ProfileName>,
        edits: &LineEdits,
    ) -> Result<AgentTypeStartLine, AgentTypeStartLineError> {
        self.agent_type_start_line_in(&USER_SCOPE, key, values, profile, edits)
            .await
    }

    /// As [`Self::agent_type_start_line_with`], each row found as `scope` finds it: the
    /// type's own profile is the project's choice, then the repository file's, then the one the
    /// type names; the profile and each component, the ones the edits put in too, come from
    /// the project's rows, then the repository file, then the user's rows. The answer says
    /// where each was found.
    ///
    /// # Errors
    /// As [`Self::agent_type_start_line_with`]. A profile of the project's rows or the
    /// repository file that names a component found nowhere is
    /// [`StartRowsError::UnknownComponents`] inside [`AgentTypeStartLineError::Line`].
    pub async fn agent_type_start_line_in(
        &self,
        scope: &StartScope,
        key: AgentTypeKey<'_>,
        values: &Values<'_>,
        profile: Option<&ProfileName>,
        edits: &LineEdits,
    ) -> Result<AgentTypeStartLine, AgentTypeStartLineError> {
        let given = profile.cloned();
        let asked_edits = edits.clone();
        let read_scope = scope.clone();
        let (by_id, asked) = match key {
            AgentTypeKey::Id(id) => (true, id.to_owned()),
            AgentTypeKey::Name(name) => (false, name.to_owned()),
        };
        let (agent_type, profile, edited_line, layout, homes) = self
            .conn()
            .with_read(move |conn| -> Result<_, AgentTypeStartLineError> {
                let tx = Transaction::new_unchecked(conn, TransactionBehavior::Deferred).seal()?;
                let key = if by_id {
                    AgentTypeKey::Id(&asked)
                } else {
                    AgentTypeKey::Name(&asked)
                };
                let scope = &read_scope;
                let (row, name, own) = type_and_profile(&tx, scope, key, given)?;
                let (profile, words, profile_home) = profile_with_words_in(&tx, scope, &name)?;
                let layout = layout_of(&tx, scope, &profile, &asked_edits)?;
                let line = edited::edited(&tx, scope, &profile, &words, &asked_edits)?;
                let mut component_homes: Vec<(ProfileName, RowHome)> = Vec::new();
                for place in &line.places {
                    if component_homes
                        .iter()
                        .any(|(name, _)| *name == place.component)
                    {
                        continue;
                    }
                    let home = found_component(&tx, scope, &place.component)?
                        .map_or(RowHome::User, |found| found.home);
                    component_homes.push((place.component.clone(), home));
                }
                let mut row_homes = component_homes.clone();
                for name in line.components() {
                    if row_homes.iter().any(|(found, _)| found == name) {
                        continue;
                    }
                    let home = found_component(&tx, scope, name)?
                        .map_or(RowHome::User, |found| found.home);
                    row_homes.push((name.clone(), home));
                }
                tx.rollback().seal()?;
                Ok((
                    row,
                    profile,
                    line,
                    layout,
                    (profile_home, own, component_homes, row_homes),
                ))
            })
            .await?;
        let (profile_home, type_profile, component_homes, row_homes) = homes;
        let declared = &agent_type.declaration;
        let own = declared.model.as_str();
        let profile_model = profile.model.as_str();
        let values = Values {
            agent_type: Some(declared.name.as_str()),
            type_id: Some(agent_type.id.as_str()),
            model: edits
                .model
                .as_deref()
                .or(values.model)
                .or((!profile_model.is_empty()).then_some(profile_model))
                .or((!own.is_empty()).then_some(own)),
            ..*values
        };
        let line = match fill_edited(&profile.name, &edited_line, &values) {
            Err(StartRowsError::Unfilled { reason, .. })
                if missing_model(&edited_line, &reason) =>
            {
                return Err(AgentTypeStartLineError::NoModel {
                    name: declared.name.clone(),
                });
            }
            filled => filled?,
        };
        let (rows, extra_row) = edited_line.rows(line.extra_place, |name| {
            row_homes
                .iter()
                .find(|(found, _)| found == name)
                .map_or(RowHome::User, |(_, home)| *home)
        });
        Ok(AgentTypeStartLine {
            agent_type,
            profile: profile.name,
            profile_home,
            type_profile,
            component_homes,
            project: scope.project_key().map(str::to_owned),
            repo_file: scope.repo_file().map(std::path::Path::to_path_buf),
            words: line.words,
            wrappers: line.wrappers,
            extra_at: line.extra_at,
            has_prompt_place: line.has_prompt_place,
            uses_board_config: line.uses_board_config,
            layout,
            taken_out: edited_line.taken_out(),
            rows,
            extra_row,
        })
    }

    /// Deletes a start profile; `Ok(false)` when none was stored. The
    /// components it named are untouched.
    ///
    /// # Errors
    /// Contention past the budget or driver failures.
    pub async fn start_profile_delete(&self, name: &ProfileName) -> Result<bool, SettingsError> {
        let params = vec![Value::Text(name.as_str().to_owned())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM start_profiles WHERE name = ?1 RETURNING name",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A replace lets through only a stored row that does not read; any other failure of the
    /// read of the previous row still fails the replace.
    #[test]
    fn a_replace_lets_through_only_a_row_that_does_not_read() {
        let corrupt: Result<(), StartRowsError> = Err(StartRowsError::Storage(
            SettingsError::CorruptRow("words".into()),
        ));
        assert!(matches!(replaced_row(corrupt), Ok(None)));
        assert!(matches!(replaced_row(Ok(7)), Ok(Some(7))));
        let newer: Result<(), StartRowsError> = Err(StartRowsError::Storage(
            SettingsError::UnsupportedSchemaVersion {
                found: 2,
                supported: 1,
            },
        ));
        assert!(matches!(
            replaced_row(newer),
            Err(StartRowsError::Storage(
                SettingsError::UnsupportedSchemaVersion { .. }
            ))
        ));
    }

    fn name(raw: &str) -> ProfileName {
        ProfileName::parse(raw).expect("name")
    }

    fn text(s: &str) -> StartPart {
        StartPart::Text(s.to_owned())
    }

    fn slot(s: &str) -> StartPart {
        StartPart::Slot(s.to_owned())
    }

    fn place(component: &str, optional: bool) -> StartEntry {
        StartEntry {
            component: name(component),
            optional,
        }
    }

    /// A settings file in a temporary folder that removes itself on drop.
    async fn store() -> (tempfile::TempDir, camino::Utf8PathBuf, SettingsDb) {
        let dir = tempfile::tempdir().expect("tempdir");
        let path =
            camino::Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
        let db = SettingsDb::open(&path).await.expect("open");
        (dir, path, db)
    }

    async fn reopen(db: SettingsDb, path: &camino::Utf8Path) -> SettingsDb {
        drop(db);
        SettingsDb::open(path).await.expect("reopen")
    }

    async fn component(db: &SettingsDb, raw: &str, words: &[StartWord]) -> StartComponent {
        db.start_component_create(&name(raw), words)
            .await
            .expect("component")
    }

    async fn no_profiles(db: &SettingsDb) {
        let listing = db.start_profile_list(None).await.expect("list");
        assert!(listing.items.is_empty(), "a refusal wrote {listing:?}");
    }

    async fn raw(db: &SettingsDb, sql: &str) {
        db.conn().execute(sql, ()).await.expect("raw write");
    }

    /// Create, get, list, update and delete for both; the words, their part
    /// order and empty parts, the before text, the place order and each
    /// optional mark come back as saved, also after a reopen.
    #[tokio::test]
    async fn component_and_profile_round_trip_with_the_optional_mark() {
        let (_dir, path, db) = store().await;
        let tool = component(&db, "tool", &[vec![text("claude")]]).await;
        let model_words = vec![vec![text("--model")], vec![text(""), slot("model")], vec![]];
        let model = component(&db, "model", &model_words).await;
        assert_eq!(model.words, model_words);
        assert_eq!(
            db.start_component_get(&name("model")).await.expect("get"),
            model
        );
        let listing = db.start_component_list(None).await.expect("list");
        assert!(!listing.truncated);
        assert_eq!(listing.items, vec![model.clone(), tool]);

        let places = vec![place("tool", false), place("model", true)];
        let profile = db
            .start_profile_create(&name("p"), "A=1", &places)
            .await
            .expect("profile");
        assert_eq!(profile.before, "A=1");
        assert_eq!(profile.components, places);
        assert_eq!(
            db.start_profile_get(&name("p")).await.expect("get"),
            profile
        );
        assert_eq!(
            db.start_profile_list(None).await.expect("list").items,
            vec![profile.clone()]
        );

        let reordered = vec![place("tool", false), place("model", false)];
        let updated = db
            .start_profile_update(&name("p"), "B=2", &reordered)
            .await
            .expect("profile update");
        assert_eq!(updated.components, reordered);
        assert_eq!(updated.before, "B=2");
        assert_eq!(updated.uuid, profile.uuid, "an update re-minted the uuid");
        assert_eq!(updated.created_at, profile.created_at);

        let new_words = vec![vec![text("--model")], vec![slot("model")]];
        let changed = db
            .start_component_update(&name("model"), &new_words)
            .await
            .expect("component update");
        assert_eq!(changed.words, new_words);
        assert_eq!(changed.uuid, model.uuid, "an update re-minted the uuid");

        let db = reopen(db, &path).await;
        assert_eq!(
            db.start_profile_get(&name("p")).await.expect("reread"),
            updated
        );
        assert_eq!(
            db.start_component_get(&name("model"))
                .await
                .expect("reread"),
            changed
        );

        assert!(matches!(
            db.start_component_create(&name("tool"), &[]).await,
            Err(StartRowsError::ComponentExists { name: n }) if n == name("tool")
        ));
        assert!(matches!(
            db.start_component_update(&name("ghost"), &[]).await,
            Err(StartRowsError::ComponentNotFound { name: n }) if n == name("ghost")
        ));
        assert!(matches!(
            db.start_profile_create(&name("p"), "", &reordered).await,
            Err(StartRowsError::ProfileExists { name: n }) if n == name("p")
        ));
        assert!(matches!(
            db.start_profile_update(&name("ghost"), "", &reordered).await,
            Err(StartRowsError::ProfileNotFound { name: n }) if n == name("ghost")
        ));

        assert!(db.start_profile_delete(&name("p")).await.expect("delete"));
        assert!(!db.start_profile_delete(&name("p")).await.expect("again"));
        assert!(matches!(
            db.start_profile_get(&name("p")).await,
            Err(StartRowsError::ProfileNotFound { .. })
        ));
        assert!(
            db.start_component_delete(&name("model"))
                .await
                .expect("delete")
        );
    }

    /// A profile is an ordered list: one component may stand twice, each time
    /// with its own place and mark, and a reopen reads every place back.
    #[tokio::test]
    async fn a_profile_may_name_one_component_twice_with_its_own_marks() {
        let (_dir, path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        component(&db, "verbose", &[vec![text("-v")]]).await;
        let places = vec![
            place("tool", false),
            place("verbose", false),
            place("verbose", true),
        ];
        db.start_profile_create(&name("p"), "", &places)
            .await
            .expect("a component named twice is a valid profile");
        db.start_component_update(&name("verbose"), &[vec![text("-vv")]])
            .await
            .expect("a change checks the profile once and passes");

        let db = reopen(db, &path).await;
        assert_eq!(
            db.start_profile_get(&name("p"))
                .await
                .expect("reread")
                .components,
            places
        );
        assert!(matches!(
            db.start_component_delete(&name("verbose")).await,
            Err(StartRowsError::NamedByProfiles { profiles, .. }) if profiles == [name("p")]
        ));
    }

    /// A component no profile names is still checked part by part: an
    /// unknown slot is refused by its name, a NUL byte is refused, and
    /// nothing is written. An update is checked the same way.
    #[tokio::test]
    async fn component_with_unknown_slot_is_refused_naming_the_slot_and_writes_nothing() {
        let (_dir, _path, db) = store().await;
        let refused = db
            .start_component_create(&name("x"), &[vec![text("--x="), slot("nope")]])
            .await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::UnknownSlot { component, slot })
                    if *component == name("x") && slot == "nope"
            ),
            "{refused:?}"
        );
        let shown = refused.expect_err("refused").to_string();
        assert!(
            shown.contains("\"x\"") && shown.contains("\"nope\""),
            "{shown}"
        );
        assert!(matches!(
            db.start_component_create(&name("x"), &[vec![text("a\0")]]).await,
            Err(StartRowsError::Nul { component }) if component == name("x")
        ));
        let listing = db.start_component_list(None).await.expect("list");
        assert!(listing.items.is_empty(), "a refusal wrote {listing:?}");

        let kept = component(&db, "x", &[vec![text("x")]]).await;
        assert!(matches!(
            db.start_component_update(&name("x"), &[vec![slot("nope")]]).await,
            Err(StartRowsError::UnknownSlot { slot, .. }) if slot == "nope"
        ));
        assert_eq!(db.start_component_get(&name("x")).await.expect("get"), kept);
    }

    /// A component alone need not make a whole command: a leading dash, a slot
    /// first, an unguarded prompt and no words at all are judged only in a
    /// profile.
    #[tokio::test]
    async fn a_lone_component_need_not_form_a_command() {
        let (_dir, _path, db) = store().await;
        component(&db, "flag", &[vec![text("-v")]]).await;
        component(&db, "prompt", &[vec![slot("prompt")]]).await;
        component(&db, "empty", &[]).await;
        assert_eq!(
            db.start_component_list(None)
                .await
                .expect("list")
                .items
                .len(),
            3
        );
    }

    /// Every missing name is named, once each, in list order, and no profile
    /// row is written.
    #[tokio::test]
    async fn profile_naming_a_missing_component_is_refused_naming_it() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        let places = [
            place("tool", false),
            place("ghost", false),
            place("other", true),
            place("ghost", true),
        ];
        let refused = db.start_profile_create(&name("p"), "", &places).await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::UnknownComponents { profile, missing })
                    if *profile == name("p") && *missing == [name("ghost"), name("other")]
            ),
            "{refused:?}"
        );
        no_profiles(&db).await;
    }

    /// The before text may hold no slot marker, carriage return or NUL byte.
    #[tokio::test]
    async fn profile_whose_before_text_holds_a_slot_is_refused() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        for before in ["cd {start_folder}", "a\rb", "a\0b"] {
            let refused = db
                .start_profile_create(&name("p"), before, &[place("tool", false)])
                .await;
            assert!(
                matches!(
                    &refused,
                    Err(StartRowsError::Profile { profile, fault: ProfileFault::BeforeText })
                        if *profile == name("p")
                ),
                "{before:?}: {refused:?}"
            );
        }
        no_profiles(&db).await;
    }

    /// The first place must be required and hold the program word `claude` or `codex`, alone
    /// or after wrapper words.
    #[tokio::test]
    async fn profile_with_a_bad_program_word_is_refused() {
        let (_dir, _path, db) = store().await;
        component(&db, "dash", &[vec![text("-x")]]).await;
        component(&db, "slotted", &[vec![slot("model")]]).await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        component(&db, "empty", &[]).await;
        component(&db, "assign", &[vec![text("A=1")], vec![text("tool")]]).await;
        let cases = [
            (vec![place("dash", false)], Some("dash")),
            (vec![place("assign", false)], Some("assign")),
            (vec![place("slotted", false)], Some("slotted")),
            (
                vec![place("tool", true), place("tool", false)],
                Some("tool"),
            ),
            (
                vec![place("empty", false), place("tool", false)],
                Some("empty"),
            ),
            (vec![], None),
        ];
        for (places, first) in cases {
            let refused = db.start_profile_create(&name("p"), "", &places).await;
            let expected = first.map(name);
            assert!(
                matches!(
                    &refused,
                    Err(StartRowsError::Profile {
                        fault: ProfileFault::Program { component, .. },
                        ..
                    }) if *component == expected
                ),
                "{places:?}: {refused:?}"
            );
        }
        no_profiles(&db).await;
    }

    /// A profile runs `claude` or `codex`, written exactly so: both are saved; `sh`, `env`,
    /// `Claude`, `/usr/bin/claude` and an empty word are refused, and each refusal names the
    /// word and the two programs it may run. Control: add `"sh"` to `PROGRAMS` and `sh` is
    /// saved; drop `allowed_programs` from the `Program` message and the words check fails.
    #[tokio::test]
    async fn a_profile_runs_only_claude_or_codex_and_the_refusal_names_both() {
        let (_dir, _path, db) = store().await;
        for (n, good) in ["claude", "codex"].into_iter().enumerate() {
            let component_name = format!("good{n}");
            component(&db, &component_name, &[vec![text(good)]]).await;
            db.start_profile_create(
                &name(&format!("p{n}")),
                "",
                &[place(&component_name, false)],
            )
            .await
            .expect(good);
        }
        for (n, bad) in ["sh", "env", "Claude", "/usr/bin/claude", ""]
            .into_iter()
            .enumerate()
        {
            let component_name = format!("bad{n}");
            component(&db, &component_name, &[vec![text(bad)]]).await;
            let refused = db
                .start_profile_create(&name("q"), "", &[place(&component_name, false)])
                .await
                .expect_err(bad);
            assert!(
                matches!(
                    &refused,
                    StartRowsError::Profile {
                        fault: ProfileFault::Program { component: Some(c), word: Some(w) },
                        ..
                    } if *c == name(&component_name) && w == bad
                ),
                "{bad:?}: {refused:?}"
            );
            let shown = refused.to_string();
            assert!(
                shown.contains(&format!("{bad:?}"))
                    && shown.contains("\"claude\"")
                    && shown.contains("\"codex\""),
                "{bad:?}: {shown}"
            );
        }
        assert!(matches!(
            db.start_profile_get(&name("q")).await,
            Err(StartRowsError::ProfileNotFound { .. })
        ));
    }

    /// A refused first place behind wrapper words names the word where its program word goes
    /// wrong, not a wrapper: the word after the wrappers, or the last wrapper when none follows.
    ///
    /// Red: in `fault_of`, change `word: program_text(resolved, wrappers),` to
    /// `word: program_text(resolved, 0),`.
    #[tokio::test]
    async fn a_refusal_behind_wrappers_names_the_word_that_is_no_program() {
        let (_dir, _path, db) = store().await;
        component(
            &db,
            "flagged",
            &[vec![text("ful")], vec![text("-x")], vec![text("claude")]],
        )
        .await;
        component(&db, "unended", &[vec![text("ful")], vec![text("ocx")]]).await;
        for (component_name, word) in [("flagged", "-x"), ("unended", "ocx")] {
            let refused = db
                .start_profile_create(&name("q"), "", &[place(component_name, false)])
                .await
                .expect_err(component_name);
            assert!(
                matches!(
                    &refused,
                    StartRowsError::Profile {
                        fault: ProfileFault::Program { word: Some(w), .. },
                        ..
                    } if w == word
                ),
                "{component_name}: {refused:?}"
            );
            assert!(
                refused.to_string().contains(&format!("{word:?}")),
                "{refused}"
            );
        }
        no_profiles(&db).await;
    }

    /// The first prompt needs a literal `--` before it, a `--flag=` word, or
    /// the last word of the line.
    #[tokio::test]
    async fn profile_with_prompt_outside_a_guard_is_refused() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        component(&db, "prompt", &[vec![slot("prompt")], vec![text("--last")]]).await;
        component(&db, "guard", &[vec![text("--")]]).await;
        let refused = db
            .start_profile_create(
                &name("p"),
                "",
                &[place("tool", false), place("prompt", false)],
            )
            .await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::Profile {
                    fault: ProfileFault::PromptPosition { component, word: 0 },
                    ..
                }) if *component == name("prompt")
            ),
            "{refused:?}"
        );
        no_profiles(&db).await;
        let guarded = [
            place("tool", false),
            place("guard", false),
            place("prompt", false),
        ];
        db.start_profile_create(&name("p"), "", &guarded)
            .await
            .expect("a guarded prompt is valid");
    }

    /// A slot that reaches a profile save from a stored row the store did not
    /// write is named from the stored parts, with its component and profile.
    #[tokio::test]
    async fn profile_save_names_an_unknown_slot_from_the_stored_parts() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        component(&db, "extra", &[vec![text("x")]]).await;
        raw(
            &db,
            r#"UPDATE start_components SET words = '[[{"slot":"nope"}]]' WHERE name = 'extra'"#,
        )
        .await;
        let refused = db
            .start_profile_create(
                &name("p"),
                "",
                &[place("tool", false), place("extra", true)],
            )
            .await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::Profile {
                    profile,
                    fault: ProfileFault::UnknownSlot { component, slot },
                }) if *profile == name("p") && *component == name("extra") && slot == "nope"
            ),
            "{refused:?}"
        );
        no_profiles(&db).await;
    }

    /// The delete check and the delete are one write: a named component stays,
    /// the refusal names every profile naming it, ascending.
    #[tokio::test]
    async fn component_named_by_a_profile_is_not_deleted_and_the_refusal_names_the_profile() {
        let (_dir, _path, db) = store().await;
        let tool = component(&db, "tool", &[vec![text("claude")]]).await;
        component(&db, "loose", &[vec![text("x")]]).await;
        db.start_profile_create(&name("q"), "", &[place("tool", false)])
            .await
            .expect("q");
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");
        let refused = db.start_component_delete(&name("tool")).await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::NamedByProfiles { component, profiles, project_profiles })
                    if *component == name("tool") && *profiles == [name("p"), name("q")]
                        && project_profiles.is_empty()
            ),
            "{refused:?}"
        );
        assert_eq!(
            db.start_component_get(&name("tool")).await.expect("kept"),
            tool
        );
        assert!(
            db.start_component_delete(&name("loose"))
                .await
                .expect("an unnamed component deletes")
        );
        assert!(
            !db.start_component_delete(&name("loose"))
                .await
                .expect("a missing component is no error")
        );
    }

    /// A component change is checked against each profile that names it, with
    /// the new words in place, and refused naming the profile; the old words
    /// stay. A change that keeps the profile valid is stored.
    #[tokio::test]
    async fn component_change_that_breaks_a_naming_profile_is_refused_naming_the_profile() {
        let (_dir, _path, db) = store().await;
        let tool = component(&db, "tool", &[vec![text("claude")]]).await;
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");

        let refused = db
            .start_component_update(&name("tool"), &[vec![text("-oops")]])
            .await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::BreaksProfile {
                    component,
                    profile,
                    fault: ProfileFault::Program { component: Some(first), .. },
                }) if *component == name("tool") && *profile == name("p") && *first == name("tool")
            ),
            "{refused:?}"
        );
        let unguarded = [
            vec![text("claude")],
            vec![slot("prompt")],
            vec![text("--last")],
        ];
        let refused = db.start_component_update(&name("tool"), &unguarded).await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::BreaksProfile {
                    profile,
                    fault: ProfileFault::PromptPosition { word: 1, .. },
                    ..
                }) if *profile == name("p")
            ),
            "{refused:?}"
        );
        assert_eq!(
            db.start_component_get(&name("tool")).await.expect("kept"),
            tool
        );

        let guarded = vec![vec![text("codex")], vec![text("--")], vec![slot("prompt")]];
        let changed = db
            .start_component_update(&name("tool"), &guarded)
            .await
            .expect("a change that keeps the profile valid");
        assert_eq!(changed.words, guarded);
    }

    /// A shared component whose change breaks only the second profile by name:
    /// the refusal names that profile, and after a reopen the component and
    /// both profiles read back unchanged.
    #[tokio::test]
    async fn a_change_that_breaks_only_the_second_profile_names_it_and_writes_nothing() {
        let (_dir, path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        component(&db, "guard", &[vec![text("--")]]).await;
        let shared = component(&db, "shared", &[vec![text("x")]]).await;
        let a = db
            .start_profile_create(
                &name("a"),
                "",
                &[
                    place("tool", false),
                    place("guard", false),
                    place("shared", false),
                ],
            )
            .await
            .expect("a");
        let b = db
            .start_profile_create(
                &name("b"),
                "",
                &[place("tool", false), place("shared", true)],
            )
            .await
            .expect("b");

        let refused = db
            .start_component_update(
                &name("shared"),
                &[vec![slot("prompt")], vec![text("--last")]],
            )
            .await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::BreaksProfile {
                    component,
                    profile,
                    fault: ProfileFault::PromptPosition { component: at, word: 0 },
                }) if *component == name("shared") && *profile == name("b") && *at == name("shared")
            ),
            "{refused:?}"
        );

        let db = reopen(db, &path).await;
        assert_eq!(
            db.start_component_get(&name("shared")).await.expect("kept"),
            shared
        );
        assert_eq!(db.start_profile_get(&name("a")).await.expect("a"), a);
        assert_eq!(db.start_profile_get(&name("b")).await.expect("b"), b);
    }

    /// A refused profile update writes nothing: the stored before text and
    /// places read back unchanged, also after a reopen.
    #[tokio::test]
    async fn a_refused_profile_update_leaves_the_stored_profile() {
        let (_dir, path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        component(&db, "dash", &[vec![text("-x")]]).await;
        let kept = db
            .start_profile_create(&name("p"), "A=1", &[place("tool", false)])
            .await
            .expect("p");
        let missing = db
            .start_profile_update(
                &name("p"),
                "",
                &[place("tool", false), place("ghost", true)],
            )
            .await;
        assert!(
            matches!(
                &missing,
                Err(StartRowsError::UnknownComponents { missing, .. })
                    if *missing == [name("ghost")]
            ),
            "{missing:?}"
        );
        let before = db
            .start_profile_update(&name("p"), "cd {start_folder}", &[place("tool", false)])
            .await;
        assert!(
            matches!(
                &before,
                Err(StartRowsError::Profile {
                    fault: ProfileFault::BeforeText,
                    ..
                })
            ),
            "{before:?}"
        );
        let program = db
            .start_profile_update(&name("p"), "", &[place("dash", false)])
            .await;
        assert!(
            matches!(
                &program,
                Err(StartRowsError::Profile {
                    fault: ProfileFault::Program { .. },
                    ..
                })
            ),
            "{program:?}"
        );
        let stored = db.start_profile_get(&name("p")).await.expect("kept");
        assert_eq!(stored, kept);
        let db = reopen(db, &path).await;
        let reread = db.start_profile_get(&name("p")).await.expect("reread");
        assert_eq!(reread, kept);
    }

    /// A component row whose words no longer read can still be found as
    /// taken, replaced and deleted. A profile row whose list holds a place
    /// that is no object, or a name not in stored form, is reported as a
    /// corrupt row naming it.
    #[tokio::test]
    async fn rows_that_do_not_read_stay_reachable_and_are_reported_by_name() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        component(&db, "loose", &[vec![text("x")]]).await;
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");
        let bad_words = r#"'[[{"text":"a","slot":"b"}]]'"#;
        raw(
            &db,
            &format!("UPDATE start_components SET words = {bad_words} WHERE name = 'loose'"),
        )
        .await;
        assert!(
            db.start_component_delete(&name("loose"))
                .await
                .expect("a row that does not read still deletes")
        );
        raw(
            &db,
            &format!("UPDATE start_components SET words = {bad_words} WHERE name = 'tool'"),
        )
        .await;
        assert!(matches!(
            db.start_component_create(&name("tool"), &[]).await,
            Err(StartRowsError::ComponentExists { .. })
        ));
        let repaired = db
            .start_component_update(&name("tool"), &[vec![text("claude")]])
            .await
            .expect("a row that does not read can be replaced");
        assert_eq!(repaired.words, vec![vec![text("claude")]]);

        raw(
            &db,
            r#"UPDATE start_profiles SET components = '["tool"]' WHERE name = 'p'"#,
        )
        .await;
        for refused in [
            db.start_component_delete(&name("tool")).await.map(|_| ()),
            db.start_component_update(&name("tool"), &[vec![text("t")]])
                .await
                .map(|_| ()),
        ] {
            assert!(
                matches!(
                    &refused,
                    Err(StartRowsError::Storage(SettingsError::CorruptRow(row)))
                        if row.contains("start_profiles row \"p\"")
                ),
                "{refused:?}"
            );
        }

        raw(
            &db,
            r#"UPDATE start_profiles
                  SET components = '[{"component":" tool","optional":false}]'
                WHERE name = 'p'"#,
        )
        .await;
        assert!(matches!(
            db.start_profile_get(&name("p")).await,
            Err(StartRowsError::Storage(SettingsError::CorruptRow(_)))
        ));
    }

    /// A stored part is exactly one of text or slot, holding a string; any
    /// other shape is refused, and a stored row of that shape reads as corrupt.
    #[tokio::test]
    async fn a_stored_part_is_exactly_one_text_or_one_slot() {
        assert_eq!(
            serde_json::to_string(&[text("a"), slot("model")]).expect("encode"),
            r#"[{"text":"a"},{"slot":"model"}]"#
        );
        for good in [r#"{"text":"a"}"#, r#"{"slot":"model"}"#] {
            serde_json::from_str::<StartPart>(good).expect(good);
        }
        for bad in [
            r#"{"text":"a","slot":"b"}"#,
            r#"{"text":"a","text":"b"}"#,
            r#"{"slot":"x","slot":"nope"}"#,
            r#"{}"#,
            r#"{"text":"a","extra":"b"}"#,
            r#"{"text":1}"#,
            r#"{"slot":null}"#,
            r#"{"other":"a"}"#,
            r#""a""#,
        ] {
            assert!(
                serde_json::from_str::<StartPart>(bad).is_err(),
                "{bad} was read"
            );
        }

        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");
        raw(
            &db,
            r#"UPDATE start_components SET words = '[[{"text":"a","slot":"b"}]]'
               WHERE name = 'tool'"#,
        )
        .await;
        assert!(matches!(
            db.start_component_get(&name("tool")).await,
            Err(StartRowsError::Storage(SettingsError::CorruptRow(_)))
        ));
        raw(
            &db,
            r#"UPDATE start_profiles
                  SET components = '[{"component":"tool","optional":false,"extra":1}]'
                WHERE name = 'p'"#,
        )
        .await;
        assert!(matches!(
            db.start_profile_get(&name("p")).await,
            Err(StartRowsError::Storage(SettingsError::CorruptRow(_)))
        ));
    }

    /// A made-up text that stands for a secret a user stored in a row.
    const STORED: &str = "MADEUPstored0text";

    /// The `Debug` form of a part, a component and a profile holds no stored
    /// text: not a word's text, not a slot's spelling, not the before text.
    #[tokio::test]
    async fn the_debug_form_of_a_row_shows_no_stored_text() {
        let (_dir, _path, db) = store().await;
        let tool = component(&db, "tool", &[vec![text("claude")], vec![text(STORED)]]).await;
        let profile = db
            .start_profile_create(
                &name("p"),
                &format!("STORED_A={STORED}"),
                &[place("tool", false)],
            )
            .await
            .expect("p");
        for shown in [
            format!("{tool:?}"),
            format!("{tool:#?}"),
            format!("{profile:?}"),
            format!("{profile:#?}"),
            format!("{:?}", [text(STORED), slot(STORED)]),
        ] {
            assert!(!shown.contains(STORED), "{shown}");
        }
        assert!(format!("{tool:?}").contains("tool"));
        assert!(format!("{profile:?}").contains("<26 bytes>"));
    }

    /// A stored row that does not read says where it stops reading and quotes
    /// nothing of the stored text, in its message and in its `Debug` form.
    #[tokio::test]
    async fn a_row_that_does_not_read_quotes_nothing_of_it() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");
        raw(
            &db,
            &format!(
                r#"UPDATE start_components SET words = '[[{{"text":"a"}},"{STORED}"]]'
                   WHERE name = 'tool'"#
            ),
        )
        .await;
        raw(
            &db,
            &format!(r#"UPDATE start_profiles SET components = '["{STORED}"]' WHERE name = 'p'"#),
        )
        .await;
        for refused in [
            db.start_component_get(&name("tool")).await.map(|_| ()),
            db.start_profile_get(&name("p")).await.map(|_| ()),
        ] {
            let e = refused.expect_err("the row does not read");
            assert!(matches!(
                &e,
                StartRowsError::Storage(SettingsError::CorruptRow(_))
            ));
            for shown in [e.to_string(), format!("{e:?}")] {
                assert!(!shown.contains(STORED), "{shown}");
                assert!(shown.contains("error at line 1, column"), "{shown}");
            }
        }
    }

    /// `len` bytes of an obviously made-up text, cycling `FAKEfake0`.
    fn fake(len: usize) -> String {
        "FAKEfake0".chars().cycle().take(len).collect()
    }

    /// Neither the message nor the `Debug` form of a refusal holds `fixture`.
    fn shows_nothing_of(e: &StartRowsError, fixture: &str) {
        for shown in [e.to_string(), format!("{e:?}")] {
            assert!(!shown.contains(fixture), "{shown}");
        }
    }

    async fn no_components(db: &SettingsDb) {
        let listing = db.start_component_list(None).await.expect("list");
        assert!(listing.items.is_empty(), "a refusal wrote {listing:?}");
    }

    /// A known-prefix word is refused naming the component, shows nothing of
    /// the word, and writes no row.
    #[tokio::test]
    async fn a_component_word_that_looks_like_a_key_is_refused_without_showing_it() {
        let (_dir, _path, db) = store().await;
        let key = format!("sk-ant-{}", fake(24));
        let e = db
            .start_component_create(
                &name("tool"),
                &[vec![text("tool")], vec![text(&format!("--key={key}"))]],
            )
            .await
            .expect_err("a key-like word is refused");
        assert!(
            matches!(
                &e,
                StartRowsError::KeyLike { component, rule: KeyRule::KnownPrefix }
                    if *component == name("tool")
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
        no_components(&db).await;
    }

    /// Two literal parts that each pass alone join into one argument, so the
    /// key shape they make together is refused.
    #[tokio::test]
    async fn adjacent_literal_parts_are_screened_as_one_text() {
        let (_dir, _path, db) = store().await;
        let tail = fake(24);
        let e = db
            .start_component_create(
                &name("tool"),
                &[vec![text("tool")], vec![text("--key=sk-ant-"), text(&tail)]],
            )
            .await
            .expect_err("the joined parts are refused");
        assert!(
            matches!(
                &e,
                StartRowsError::KeyLike { component, rule: KeyRule::KnownPrefix }
                    if *component == name("tool")
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &tail);
        no_components(&db).await;
    }

    /// A slot name in a key shape is refused as key-like before the unknown
    /// slot check could show its spelling. The text before it joins the word's
    /// spelling, so only the screen of the slot name alone can match.
    #[tokio::test]
    async fn a_slot_name_that_looks_like_a_key_is_refused_before_the_slot_check() {
        let (_dir, _path, db) = store().await;
        let key = format!("ghp_{}", fake(30));
        let e = db
            .start_component_create(
                &name("tool"),
                &[vec![text("tool")], vec![text("x"), slot(&key)]],
            )
            .await
            .expect_err("a key-like slot name is refused");
        assert!(
            matches!(
                &e,
                StartRowsError::KeyLike { component, rule: KeyRule::KnownPrefix }
                    if *component == name("tool")
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
        no_components(&db).await;
    }

    /// A key cut into a literal part and a slot name is refused as key-like:
    /// neither piece matches alone, and the unknown slot check would otherwise
    /// show the slot's spelling.
    #[tokio::test]
    async fn a_key_cut_into_a_text_and_a_slot_name_is_refused_before_the_slot_check() {
        let (_dir, _path, db) = store().await;
        let tail = fake(24);
        let e = db
            .start_component_create(
                &name("tool"),
                &[vec![text("tool")], vec![text("--key=sk-ant-"), slot(&tail)]],
            )
            .await
            .expect_err("a key cut in two is refused");
        assert!(
            matches!(
                &e,
                StartRowsError::KeyLike { component, rule: KeyRule::KnownPrefix }
                    if *component == name("tool")
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &tail);
        no_components(&db).await;
    }

    /// A key that follows a slot in one word is refused: the literal run is
    /// screened on its own, since the slot's value is not known at a save.
    #[tokio::test]
    async fn a_key_after_a_slot_in_one_word_is_refused() {
        let (_dir, _path, db) = store().await;
        let key = format!("sk_live_{}", fake(20));
        let e = db
            .start_component_create(
                &name("tool"),
                &[vec![text("tool")], vec![slot("model"), text(&key)]],
            )
            .await
            .expect_err("a key after a slot is refused");
        assert!(
            matches!(
                &e,
                StartRowsError::KeyLike { component, rule: KeyRule::KnownPrefix }
                    if *component == name("tool")
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
        no_components(&db).await;
    }

    /// A key that stands before a slot in one word is refused: the run that
    /// ends at the slot is screened on its own.
    #[tokio::test]
    async fn a_key_before_a_slot_in_one_word_is_refused() {
        let (_dir, _path, db) = store().await;
        let value = fake(20);
        let e = db
            .start_component_create(
                &name("tool"),
                &[
                    vec![text("tool")],
                    vec![text(&format!("API_TOKEN={value}")), slot("a.b")],
                ],
            )
            .await
            .expect_err("a key before a slot is refused");
        assert!(
            matches!(
                &e,
                StartRowsError::KeyLike { component, rule: KeyRule::Assignment }
                    if *component == name("tool")
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &value);
        no_components(&db).await;
    }

    /// A component row that already holds a key-like word, written by hand,
    /// keeps a profile from taking it; the refusal names the component and
    /// shows no text.
    #[tokio::test]
    async fn a_stored_key_like_word_is_named_by_its_component_when_a_profile_takes_it() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        let key = format!("sk_live_{}", fake(20));
        raw(
            &db,
            &format!(
                r#"UPDATE start_components
                      SET words = '[[{{"text":"tool"}}],[{{"text":"{key}"}}]]'
                    WHERE name = 'tool'"#
            ),
        )
        .await;
        let e = db
            .start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect_err("a profile over a key-like word is refused");
        assert!(
            matches!(
                &e,
                StartRowsError::Profile {
                    fault: ProfileFault::KeyLike { component, rule: KeyRule::KnownPrefix },
                    ..
                } if *component == name("tool")
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
        no_profiles(&db).await;
    }

    /// A profile saved before names were screened can hold a key-like name. A
    /// component change that would break it is still refused, and the refusal
    /// shows no name; the component stays, also after a reopen.
    #[tokio::test]
    async fn a_stored_key_like_profile_name_is_not_shown_by_a_refused_component_update() {
        let (_dir, path, db) = store().await;
        let kept = component(&db, "tool", &[vec![text("claude")]]).await;
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");
        let key = format!("sk_live_{}", fake(20));
        raw(
            &db,
            &format!("UPDATE start_profiles SET name = '{key}' WHERE name = 'p'"),
        )
        .await;
        let e = db
            .start_component_update(&name("tool"), &[vec![text("-oops")]])
            .await
            .expect_err("the change would break the profile");
        assert!(
            matches!(
                &e,
                StartRowsError::StoredKeyLikeName {
                    rule: KeyRule::KnownPrefix,
                }
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
        let db = reopen(db, &path).await;
        assert_eq!(
            db.start_component_get(&name("tool")).await.expect("kept"),
            kept
        );
    }

    /// The same for a name inside the reason: a stored component with a
    /// key-like name, which the fault of the broken profile would name.
    #[tokio::test]
    async fn a_stored_key_like_component_name_is_not_shown_inside_a_fault() {
        let (_dir, path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        let guard = component(&db, "guard", &[vec![text("--")]]).await;
        component(&db, "prompt", &[vec![slot("prompt")], vec![text("--last")]]).await;
        db.start_profile_create(
            &name("p"),
            "",
            &[
                place("tool", false),
                place("guard", false),
                place("prompt", false),
            ],
        )
        .await
        .expect("p");
        let key = format!("sk_live_{}", fake(20));
        raw(
            &db,
            &format!("UPDATE start_components SET name = '{key}' WHERE name = 'prompt'"),
        )
        .await;
        raw(
            &db,
            &format!(
                r#"UPDATE start_profiles
                      SET components = replace(components, '"prompt"', '"{key}"')
                    WHERE name = 'p'"#
            ),
        )
        .await;
        let e = db
            .start_component_update(&name("guard"), &[vec![text("x")]])
            .await
            .expect_err("the prompt loses its guard");
        assert!(
            matches!(
                &e,
                StartRowsError::StoredKeyLikeName {
                    rule: KeyRule::KnownPrefix,
                }
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
        let db = reopen(db, &path).await;
        assert_eq!(
            db.start_component_get(&name("guard")).await.expect("kept"),
            guard
        );
    }

    /// A delete refused because profiles name the component shows no stored
    /// profile name that looks like a key, and deletes nothing.
    #[tokio::test]
    async fn a_stored_key_like_profile_name_is_not_shown_by_a_refused_delete() {
        let (_dir, _path, db) = store().await;
        let kept = component(&db, "tool", &[vec![text("claude")]]).await;
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");
        let key = format!("sk_live_{}", fake(20));
        raw(
            &db,
            &format!("UPDATE start_profiles SET name = '{key}' WHERE name = 'p'"),
        )
        .await;
        let e = db
            .start_component_delete(&name("tool"))
            .await
            .expect_err("a profile names it");
        assert!(
            matches!(
                &e,
                StartRowsError::StoredKeyLikeName {
                    rule: KeyRule::KnownPrefix,
                }
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
        assert_eq!(
            db.start_component_get(&name("tool")).await.expect("kept"),
            kept
        );
    }

    /// A stored profile that names a component no row holds is reported
    /// without its key-like name.
    #[tokio::test]
    async fn a_stored_key_like_profile_name_is_not_shown_with_its_missing_components() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");
        let key = format!("sk_live_{}", fake(20));
        raw(
            &db,
            &format!(
                r#"UPDATE start_profiles
                      SET name = '{key}',
                          components = '[{{"component":"tool","optional":false}},
                                         {{"component":"gone","optional":false}}]'
                    WHERE name = 'p'"#
            ),
        )
        .await;
        let e = db
            .start_component_update(&name("tool"), &[vec![text("t")]])
            .await
            .expect_err("a naming profile names a missing component");
        assert!(
            matches!(
                &e,
                StartRowsError::StoredKeyLikeName {
                    rule: KeyRule::KnownPrefix,
                }
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
    }

    /// A read by a name that looks like a key does not show the name back
    /// when no row has it. A row that does have such a name, saved before
    /// names were screened, still reads, and still deletes once no profile
    /// names it; a refused delete shows neither name.
    #[tokio::test]
    async fn a_read_or_delete_by_a_key_like_name_does_not_show_the_name() {
        let (_dir, _path, db) = store().await;
        let key = format!("sk_live_{}", fake(20));
        let asked = name(&key);
        for e in [
            db.start_component_get(&asked).await.map(|_| ()),
            db.start_profile_get(&asked).await.map(|_| ()),
        ] {
            let e = e.expect_err("no row has the name");
            assert!(
                matches!(
                    &e,
                    StartRowsError::KeyLikeName {
                        rule: KeyRule::KnownPrefix,
                    }
                ),
                "{e:?}"
            );
            shows_nothing_of(&e, &key);
        }
        assert!(matches!(
            db.start_component_get(&name("gone")).await,
            Err(StartRowsError::ComponentNotFound { name: asked }) if asked == name("gone")
        ));

        component(&db, "tool", &[vec![text("claude")]]).await;
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");
        raw(
            &db,
            &format!("UPDATE start_components SET name = '{key}' WHERE name = 'tool'"),
        )
        .await;
        raw(
            &db,
            &format!(
                r#"UPDATE start_profiles
                      SET components = replace(components, '"tool"', '"{key}"')
                    WHERE name = 'p'"#
            ),
        )
        .await;
        let stored = db.start_component_get(&asked).await.expect("it reads");
        assert_eq!(stored.name, asked);
        let e = db
            .start_component_delete(&asked)
            .await
            .expect_err("a profile names it");
        assert!(
            matches!(
                &e,
                StartRowsError::StoredKeyLikeName {
                    rule: KeyRule::KnownPrefix,
                }
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
        assert!(db.start_profile_delete(&name("p")).await.expect("p goes"));
        assert!(db.start_component_delete(&asked).await.expect("it goes"));
        no_components(&db).await;
    }

    /// A stored row that does not read is reported without its name when the
    /// name looks like a key.
    #[tokio::test]
    async fn a_row_that_does_not_read_is_not_named_by_a_key_like_name() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        db.start_profile_create(&name("p"), "", &[place("tool", false)])
            .await
            .expect("p");
        let key = format!("sk_live_{}", fake(20));
        raw(
            &db,
            &format!(
                r#"UPDATE start_profiles SET name = '{key}', components = '["x"]'
                    WHERE name = 'p'"#
            ),
        )
        .await;
        let e = db
            .start_component_update(&name("tool"), &[vec![text("t")]])
            .await
            .expect_err("a naming profile does not read");
        assert!(
            matches!(&e, StartRowsError::Storage(SettingsError::CorruptRow(_))),
            "{e:?}"
        );
        shows_nothing_of(&e, &key);
    }

    /// A line that was never saved meets the same screen: the pure check
    /// refuses a key-like word and a key-like before text, and names no text.
    #[test]
    fn the_pure_check_screens_a_line_that_was_never_saved() {
        let key = format!("sk_live_{}", fake(20));
        let program: Argument<'_> = &[Part::Text("tool")];
        let flag = [Part::Text("--x="), Part::Text(&key)];
        let words = [program, flag.as_slice()];
        let components = [Component {
            optional: false,
            words: &words,
        }];
        let in_a_word = Template {
            before: "",
            components: &components,
        }
        .validate()
        .expect_err("a key-like word is refused");
        assert_eq!(in_a_word.failure, Failure::KeyLike(KeyRule::KnownPrefix));
        assert_eq!(in_a_word.location, Location::Part(0, 1, 0));
        assert!(!in_a_word.to_string().contains(&key));

        let plain = [program];
        let components = [Component {
            optional: false,
            words: &plain,
        }];
        let before = format!("X={key}");
        let in_before = Template {
            before: &before,
            components: &components,
        }
        .validate()
        .expect_err("a key-like before text is refused");
        assert_eq!(in_before.failure, Failure::KeyLike(KeyRule::KnownPrefix));
        assert_eq!(in_before.location, Location::Before);
        assert!(!in_before.to_string().contains(&key));
    }

    /// A key-like word in an update is refused and the stored row stays, also
    /// after a reopen.
    #[tokio::test]
    async fn a_component_update_with_a_key_like_word_leaves_the_stored_row() {
        let (_dir, path, db) = store().await;
        let kept = component(&db, "tool", &[vec![text("claude")]]).await;
        let value = fake(20);
        let e = db
            .start_component_update(
                &name("tool"),
                &[
                    vec![text("tool")],
                    vec![text(&format!("API_TOKEN={value}"))],
                ],
            )
            .await
            .expect_err("a key-like word is refused");
        assert!(
            matches!(
                &e,
                StartRowsError::KeyLike { component, rule: KeyRule::Assignment }
                    if *component == name("tool")
            ),
            "{e:?}"
        );
        shows_nothing_of(&e, &value);
        let db = reopen(db, &path).await;
        assert_eq!(
            db.start_component_get(&name("tool")).await.expect("kept"),
            kept
        );
    }

    /// A before text that assigns a key-like value to a secret name is refused
    /// on create and on update; nothing is written.
    #[tokio::test]
    async fn a_before_text_that_assigns_a_key_is_refused_on_create_and_update() {
        let (_dir, path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        let value = fake(20);
        let before = format!("HYLLA_API_KEY={value}");
        let refused = |e: &StartRowsError| {
            matches!(
                e,
                StartRowsError::Profile {
                    profile,
                    fault: ProfileFault::BeforeKeyLike { rule: KeyRule::Assignment },
                } if *profile == name("p")
            )
        };
        let e = db
            .start_profile_create(&name("p"), &before, &[place("tool", false)])
            .await
            .expect_err("a key-like before text is refused");
        assert!(refused(&e), "{e:?}");
        shows_nothing_of(&e, &value);
        no_profiles(&db).await;

        let kept = db
            .start_profile_create(&name("p"), "A=1", &[place("tool", false)])
            .await
            .expect("p");
        let e = db
            .start_profile_update(&name("p"), &before, &[place("tool", false)])
            .await
            .expect_err("a key-like before text is refused");
        assert!(refused(&e), "{e:?}");
        shows_nothing_of(&e, &value);
        let db = reopen(db, &path).await;
        assert_eq!(db.start_profile_get(&name("p")).await.expect("kept"), kept);
    }

    /// A name in a key shape is refused before any check that shows a name:
    /// a component's name, a profile's name, and a component a profile lists.
    /// A name is any text that is not blank, so a key shape parses as one.
    #[tokio::test]
    async fn a_name_that_looks_like_a_key_is_refused_without_showing_it() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        let key = format!("sk_live_{}", fake(20));
        let keyed = name(&key);
        let refusals = [
            db.start_component_create(&keyed, &[vec![text("tool")]])
                .await
                .map(|_| ()),
            db.start_component_update(&keyed, &[vec![text("tool")]])
                .await
                .map(|_| ()),
            db.start_profile_create(&keyed, "", &[place("tool", false)])
                .await
                .map(|_| ()),
            db.start_profile_update(&keyed, "", &[place("tool", false)])
                .await
                .map(|_| ()),
            db.start_profile_create(&name("p"), "", &[place("tool", false), place(&key, true)])
                .await
                .map(|_| ()),
        ];
        for refused in refusals {
            let e = refused.expect_err("a key-like name is refused");
            assert!(
                matches!(
                    &e,
                    StartRowsError::KeyLikeName {
                        rule: KeyRule::KnownPrefix,
                    }
                ),
                "{e:?}"
            );
            shows_nothing_of(&e, &key);
        }
        no_profiles(&db).await;
        let listing = db.start_component_list(None).await.expect("list");
        assert_eq!(listing.items.len(), 1, "a refusal wrote a component");
    }

    /// Long ordinary flags, paths, a model name and a plain before text are
    /// saved.
    #[tokio::test]
    async fn ordinary_long_flags_and_paths_are_saved() {
        let (_dir, _path, db) = store().await;
        let words = vec![
            vec![text("claude")],
            vec![text("--allow-something-very-long-flag-name-here")],
            vec![text("--add-dir")],
            vec![text(
                "/Users/example/Developer/SomeProject/Sub0Folder/AnotherFolder1/Level2/Docs",
            )],
            vec![text("--model")],
            vec![text("claude-opus-4-5-20251101")],
            vec![text("--settings="), slot("settings_file")],
        ];
        let saved = component(&db, "tool", &words).await;
        assert_eq!(saved.words, words);
        let profile = db
            .start_profile_create(
                &name("p"),
                "HYLLA_MADE_UP_MODE=1 HYLLA_HOME=$HOME/.hylla",
                &[place("tool", false)],
            )
            .await
            .expect("an ordinary profile is saved");
        assert_eq!(
            profile.before,
            "HYLLA_MADE_UP_MODE=1 HYLLA_HOME=$HOME/.hylla"
        );
    }

    /// A before text that is not plain `NAME=value` words is refused at a save and, in a row
    /// saved before the rule, at the fill; so is a program word that holds a `=`. Typed,
    /// `export` would take every word as its argument, `eval` would run the prompt as shell,
    /// and `A=1` as the program word would run the next word. Control: make `check_before`
    /// answer `Ok(())` and the before texts pass; make `program_of` take any literal word and
    /// the stored `A=1` program fills.
    #[tokio::test]
    async fn a_before_text_or_program_word_a_shell_would_run_is_refused_at_save_and_fill() {
        let (_dir, _path, db) = store().await;
        component(&db, "tool", &[vec![text("claude")]]).await;
        for before in ["export A=1", "A=1 eval", "eval", "A=$(date)", "A=1;B=2"] {
            let refused = db
                .start_profile_create(&name("p"), before, &[place("tool", false)])
                .await;
            assert!(
                matches!(
                    &refused,
                    Err(StartRowsError::Profile {
                        fault: ProfileFault::BeforeText,
                        ..
                    })
                ),
                "{before:?}: {refused:?}"
            );
        }
        no_profiles(&db).await;

        db.start_profile_create(&name("p"), "A=1", &[place("tool", false)])
            .await
            .expect("p");
        raw(
            &db,
            "UPDATE start_profiles SET before_text = 'export A=1' WHERE name = 'p'",
        )
        .await;
        let refused = db.start_line(&name("p"), &Values::default()).await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::Profile { profile, fault: ProfileFault::BeforeText })
                    if *profile == name("p")
            ),
            "{refused:?}"
        );

        raw(
            &db,
            "UPDATE start_profiles SET before_text = 'A=1' WHERE name = 'p'",
        )
        .await;
        db.start_line(&name("p"), &Values::default())
            .await
            .expect("the mended row fills");
        raw(
            &db,
            r#"UPDATE start_components SET words = '[[{"text":"A=1"}],[{"text":"tool"}]]'
               WHERE name = 'tool'"#,
        )
        .await;
        let refused = db.start_line(&name("p"), &Values::default()).await;
        assert!(
            matches!(
                &refused,
                Err(StartRowsError::Profile { fault: ProfileFault::Program { component, .. }, .. })
                    if *component == Some(name("tool"))
            ),
            "{refused:?}"
        );
    }
}
