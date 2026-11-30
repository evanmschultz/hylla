//! One launch's own call: the start profile it uses, the model it names and the changes it
//! makes to its start line, as a person types them and as an agent's record keeps them.
//!
//! [`LaunchCall`] holds each change as typed, so the record keeps what was asked and a later
//! start of the same agent asks the same. [`LaunchCall::edits`] reads the changes into
//! [`LineEdits`]; the start line applies them to the profile it reads
//! ([`crate::SettingsDb::agent_type_start_line_with`]), and the whole line then meets every
//! rule a stored profile meets.
//!
//! A place is a component's place in the start profile, counted from one, in the order the
//! profile lists them. A word is a word of the component at that place, counted from one.
//!
//! An agent's record keeps its call as a [`KeptCall`]: the call, and the [`CallLayout`] its
//! place changes were counted against, so a later start refuses a kept change whose places
//! have moved instead of changing another component.

use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::agent_types::model_fault;
use crate::key_shape::key_like;
use crate::launcher_arguments::assignment_word;
use crate::{ProfileName, RowHome};

/// One launch's call, each change as typed. Empty is the type's own line.
///
/// Stored on an agent's record as JSON. Every field may be left out, so a call saved by an
/// older build, which knew fewer fields, still reads. A field this build does not know is
/// refused, not skipped: a call saved by a later build is never started with part of its
/// changes left out. After a downgrade such an agent starts again with `--reset-call`, or
/// from its type.
#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LaunchCall {
    /// On a saved start: start from the type's own line and leave out the call the record
    /// keeps; the changes this call gives are the whole call. Never kept on a record.
    #[serde(skip)]
    pub reset: bool,
    /// The start profile used in place of the type's own, by name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<String>,
    /// The model that fills the `{model}` slot, before the profile's and the type's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    /// `NAME=VALUE` words set in the before text: a name it already sets takes the new value,
    /// a new name is added at its end.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub set: Vec<String>,
    /// Names taken out of the before text.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unset: Vec<String>,
    /// `<place>=<component>`: the stored component that stands at that place in place of the
    /// profile's own.
    #[serde(default, rename = "use", skip_serializing_if = "Vec::is_empty")]
    pub uses: Vec<String>,
    /// `<place>.<word>=<text>`: one word of the component at that place, as literal text.
    #[serde(default, rename = "word", skip_serializing_if = "Vec::is_empty")]
    pub words: Vec<String>,
    /// `<place>=<component>`: a stored component put in before that place; one past the last
    /// place puts it at the end.
    #[serde(default, rename = "add", skip_serializing_if = "Vec::is_empty")]
    pub adds: Vec<String>,
    /// `<place>`: a place taken out of the line.
    #[serde(default, rename = "drop", skip_serializing_if = "Vec::is_empty")]
    pub drops: Vec<String>,
}

/// Shows how many changes of each kind the call holds, never their text: a word or a value
/// is the person's own text, and a `Debug` form ends up in logs.
impl std::fmt::Debug for LaunchCall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LaunchCall")
            .field("reset", &self.reset)
            .field("profile", &self.profile.is_some())
            .field("model", &self.model.is_some())
            .field("set", &self.set.len())
            .field("unset", &self.unset.len())
            .field("use", &self.uses.len())
            .field("word", &self.words.len())
            .field("add", &self.adds.len())
            .field("drop", &self.drops.len())
            .finish()
    }
}

/// One launch's changes to its start line, read from a [`LaunchCall`]. Places and words are
/// counted from one, as typed.
#[derive(Clone, Default, PartialEq, Eq)]
pub struct LineEdits {
    /// The model that fills the `{model}` slot.
    pub model: Option<String>,
    /// Each `NAME=VALUE` word to set, whole, by its name.
    pub set: Vec<(String, String)>,
    /// Each name to take out of the before text.
    pub unset: Vec<String>,
    /// Each place and the component that stands there in place of its own.
    pub uses: Vec<(usize, ProfileName)>,
    /// Each place, word and the literal text that word takes.
    pub words: Vec<(usize, usize, String)>,
    /// Each place and the component put in before it.
    pub adds: Vec<(usize, ProfileName)>,
    /// Each place taken out.
    pub drops: Vec<usize>,
}

/// Shows how many changes of each kind there are, as [`LaunchCall`]'s `Debug` does.
impl std::fmt::Debug for LineEdits {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LineEdits")
            .field("model", &self.model.is_some())
            .field("set", &self.set.len())
            .field("unset", &self.unset.len())
            .field("use", &self.uses.len())
            .field("word", &self.words.len())
            .field("add", &self.adds.len())
            .field("drop", &self.drops.len())
            .finish()
    }
}

impl LineEdits {
    /// Whether these change nothing of the line.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }
}

/// Why a launch's change to its start line is refused. It shows no value and no word text: they
/// are the person's own. A name is shown only when it does not look like a key value.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CallEditError {
    /// A change is not written in its flag's form.
    #[error("--{flag} number {at} is not {shape}")]
    Shape {
        /// The flag, with no dashes.
        flag: &'static str,
        /// Its place among the changes of that flag, counted from one.
        at: usize,
        /// The form the flag takes.
        shape: &'static str,
    },
    /// The model is no model name.
    #[error("--model {reason}")]
    Model {
        /// Which part of the rule the model broke.
        reason: &'static str,
    },
    /// A change names a place the start profile does not have.
    #[error(
        "--{flag} names place {place}, and the start profile has {places}; places are counted \
         from one, in the order the profile lists its components"
    )]
    NoPlace {
        /// The flag, with no dashes.
        flag: &'static str,
        /// The place named.
        place: usize,
        /// How many places the profile has.
        places: usize,
    },
    /// `--word` names a word the component at its place does not have.
    #[error(
        "--word names word {word} of place {place}, and the component there has {words} words; \
         words are counted from one"
    )]
    NoWord {
        /// The place named.
        place: usize,
        /// The word named.
        word: usize,
        /// How many words the component at that place has.
        words: usize,
    },
    /// Two `--use` or `--drop` changes name one place.
    #[error("place {place} is changed by more than one --use or --drop")]
    PlaceTwice {
        /// The place named twice.
        place: usize,
    },
    /// `--word` changes a place that `--drop` takes out.
    #[error("--word changes place {place}, which --drop takes out")]
    WordOnDropped {
        /// The place named.
        place: usize,
    },
    /// Two `--word` changes name one word.
    #[error("word {word} of place {place} is changed by more than one --word")]
    WordTwice {
        /// The place named.
        place: usize,
        /// The word named.
        word: usize,
    },
    /// Two `--set` changes, or a `--set` and an `--unset`, name one variable.
    #[error("{} is named by more than one --set or --unset", shown(.name))]
    NameTwice {
        /// The variable's name.
        name: String,
    },
    /// `--unset` names a variable the before text does not set.
    #[error("--unset {}: the start profile's before text sets no such name", shown(.name))]
    NotSet {
        /// The variable's name.
        name: String,
    },
}

/// A variable's name as a refusal shows it: as given, or a label when it looks like a key.
fn shown(name: &str) -> String {
    if key_like(name).is_some() {
        "a name that looks like a key value".to_owned()
    } else {
        name.to_owned()
    }
}

/// The form of a `--set` change.
const SET_SHAPE: &str = "NAME=VALUE, a shell variable name and a value of letters, digits and \
                         _ . / : , + @ -, which may start with $HOME";

/// The form of an `--unset` change.
const UNSET_SHAPE: &str = "a shell variable name: letters, digits and _, not led by a digit";

/// The form of a `--use` or `--add` change.
const PLACE_COMPONENT_SHAPE: &str = "<place>=<component>, a place counted from one and a \
                                     stored start component's name";

/// The form of a `--word` change.
const WORD_SHAPE: &str = "<place>.<word>=<text>, a place and a word counted from one and the \
                          word's new text, not empty";

/// The form of a `--drop` change.
const DROP_SHAPE: &str = "<place>, a place counted from one";

/// A place or a word counted from one: digits only, not 0.
fn counted(raw: &str) -> Option<usize> {
    if raw.is_empty() || !raw.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    raw.parse().ok().filter(|n| *n > 0)
}

/// Whether `name` is a shell variable name that does not look like a key value.
fn variable_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        && key_like(name).is_none()
}

/// A `<place>=<component>` change.
fn place_component(raw: &str) -> Option<(usize, ProfileName)> {
    let (place, name) = raw.split_once('=')?;
    if key_like(name).is_some() {
        return None;
    }
    let name = ProfileName::parse(name)
        .ok()
        .filter(|n| n.as_str() == name)?;
    Some((counted(place)?, name))
}

impl LaunchCall {
    /// Whether the call changes nothing: the type's own profile and line.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self == &Self::default()
    }

    /// The changes to the start line this call holds, each checked for its form. Whether a
    /// place or a word exists is checked against the profile when the line is read.
    ///
    /// # Errors
    /// [`CallEditError::Shape`] for a change not in its flag's form, a component name that
    /// looks like a key value too; [`CallEditError::Model`] for a model that is no model
    /// name; [`CallEditError::NameTwice`] for one variable named by two `--set` or
    /// `--unset` changes; [`CallEditError::PlaceTwice`] and [`CallEditError::WordTwice`]
    /// for one place or word changed twice; [`CallEditError::WordOnDropped`].
    pub fn edits(&self) -> Result<LineEdits, CallEditError> {
        let shape = |flag: &'static str, at: usize, shape: &'static str| CallEditError::Shape {
            flag,
            at: at + 1,
            shape,
        };
        let model = match &self.model {
            None => None,
            Some(model) if model.is_empty() => {
                return Err(CallEditError::Model { reason: "is empty" });
            }
            Some(model) => {
                if let Some(reason) = model_fault(model) {
                    return Err(CallEditError::Model { reason });
                }
                Some(model.clone())
            }
        };
        let mut named: Vec<&str> = Vec::new();
        let mut set = Vec::with_capacity(self.set.len());
        for (at, word) in self.set.iter().enumerate() {
            let name = word
                .split_once('=')
                .map(|(name, _)| name)
                .filter(|name| variable_name(name) && assignment_word(word))
                .ok_or_else(|| shape("set", at, SET_SHAPE))?;
            if named.contains(&name) {
                return Err(CallEditError::NameTwice {
                    name: name.to_owned(),
                });
            }
            named.push(name);
            set.push((name.to_owned(), word.clone()));
        }
        let mut unset = Vec::with_capacity(self.unset.len());
        for (at, name) in self.unset.iter().enumerate() {
            if !variable_name(name) {
                return Err(shape("unset", at, UNSET_SHAPE));
            }
            if named.contains(&name.as_str()) {
                return Err(CallEditError::NameTwice { name: name.clone() });
            }
            named.push(name);
            unset.push(name.clone());
        }
        let mut uses = Vec::with_capacity(self.uses.len());
        for (at, raw) in self.uses.iter().enumerate() {
            uses.push(place_component(raw).ok_or_else(|| shape("use", at, PLACE_COMPONENT_SHAPE))?);
        }
        let mut adds = Vec::with_capacity(self.adds.len());
        for (at, raw) in self.adds.iter().enumerate() {
            adds.push(place_component(raw).ok_or_else(|| shape("add", at, PLACE_COMPONENT_SHAPE))?);
        }
        let mut drops = Vec::with_capacity(self.drops.len());
        for (at, raw) in self.drops.iter().enumerate() {
            drops.push(counted(raw).ok_or_else(|| shape("drop", at, DROP_SHAPE))?);
        }
        let mut changed: Vec<usize> = uses.iter().map(|(place, _)| *place).collect();
        changed.extend(&drops);
        changed.sort_unstable();
        if let Some(pair) = changed.windows(2).find(|pair| pair[0] == pair[1]) {
            return Err(CallEditError::PlaceTwice { place: pair[0] });
        }
        let mut words = Vec::with_capacity(self.words.len());
        for (at, raw) in self.words.iter().enumerate() {
            let parsed = raw.split_once('=').and_then(|(at, text)| {
                let (place, word) = at.split_once('.')?;
                Some((counted(place)?, counted(word)?, text))
            });
            let Some((place, word, text)) = parsed.filter(|(_, _, text)| !text.is_empty()) else {
                return Err(shape("word", at, WORD_SHAPE));
            };
            if drops.contains(&place) {
                return Err(CallEditError::WordOnDropped { place });
            }
            if words.iter().any(|(p, w, _)| (*p, *w) == (place, word)) {
                return Err(CallEditError::WordTwice { place, word });
            }
            words.push((place, word, text.to_owned()));
        }
        Ok(LineEdits {
            model,
            set,
            unset,
            uses,
            words,
            adds,
            drops,
        })
    }
}

impl LaunchCall {
    /// Whether the call changes a component of the line: a `--use`, `--word`, `--add` or
    /// `--drop`. Such a change counts places, so it holds only for the layout it was read
    /// against.
    #[must_use]
    pub fn changes_places(&self) -> bool {
        !(self.uses.is_empty()
            && self.words.is_empty()
            && self.adds.is_empty()
            && self.drops.is_empty())
    }

    /// Whether the call changes the before text: a `--set` or an `--unset`.
    fn changes_before(&self) -> bool {
        !(self.set.is_empty() && self.unset.is_empty())
    }

    /// This call laid over `kept`, the call an agent's record keeps, as a saved start uses it.
    /// The call has four parts: the profile, the model, the before text (every `--set` and
    /// `--unset`) and the components (every `--use`, `--word`, `--add` and `--drop`). Each
    /// part this call gives replaces that part of the kept call whole; each part it leaves out
    /// is the kept call's. With [`Self::reset`], the kept call is left out whole. The answer
    /// never asks for a reset.
    #[must_use]
    pub fn over(&self, kept: &LaunchCall) -> LaunchCall {
        let mut call = if self.reset {
            LaunchCall::default()
        } else {
            kept.clone()
        };
        call.reset = false;
        if self.reset || self.profile.is_some() {
            call.profile.clone_from(&self.profile);
        }
        if self.reset || self.model.is_some() {
            call.model.clone_from(&self.model);
        }
        if self.reset || self.changes_before() {
            call.set.clone_from(&self.set);
            call.unset.clone_from(&self.unset);
        }
        if self.reset || self.changes_places() {
            call.uses.clone_from(&self.uses);
            call.words.clone_from(&self.words);
            call.adds.clone_from(&self.adds);
            call.drops.clone_from(&self.drops);
        }
        call
    }
}

/// One component a line's place changes count against, as the line read it: a place of the
/// start profile before any change of the launch, or a component a `--use` or `--add` put
/// in. It holds the component's name and when that component was last written.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaceStamp {
    /// The component's name.
    pub component: String,
    /// When the component was last written, as the store keeps it.
    pub updated_at: String,
}

/// Every place of the start profile a line was read from, in the profile's order, then each
/// component the call's `--use` and then `--add` changes put in, in the order given. Two equal
/// layouts give every `--use`, `--word`, `--add` and `--drop` the same component and word.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct CallLayout(pub Vec<PlaceStamp>);

/// The call an agent's record keeps: the call, and when it changes places, the layout its
/// place changes were counted against. Its stored JSON refuses a field it does not know, as
/// [`LaunchCall`] does.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct KeptCall {
    /// The call, each change as typed.
    pub call: LaunchCall,
    /// The layout the call's place changes were counted against; `None` when it changes no
    /// place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub layout: Option<CallLayout>,
}

/// What one launch asks to save of its edited call, each as typed. Never kept on a record.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallSave {
    /// `--save-profile <name>`: the whole edited call saved as a new start profile.
    pub profile: Option<String>,
    /// `--save-component <place>:<name>`: the edited words of the component at that place
    /// saved as a new start component.
    pub components: Vec<String>,
    /// `--replace`: a name already taken is replaced in place of refused.
    pub replace: bool,
    /// `--user`: the rows are saved in the user's rows, for every project, in place of the
    /// rows of the project the launch runs in.
    pub user: bool,
}

/// A [`CallSave`] read: each name checked, each place counted from one, as typed.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SaveAsk {
    /// The name of the new start profile.
    pub profile: Option<ProfileName>,
    /// Each place, counted from one in the start profile as stored, and the name its edited
    /// words are saved under.
    pub components: Vec<(usize, ProfileName)>,
    /// Whether a taken name is replaced.
    pub replace: bool,
    /// Whether the rows go in the user's rows in place of the project's.
    pub user: bool,
}

/// Why a launch's save of its edited call is refused. Nothing of it is saved.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum CallSaveError {
    /// A save is not written in its flag's form.
    #[error("--{flag} number {at} is not {shape}")]
    Shape {
        /// The flag, with no dashes.
        flag: &'static str,
        /// Its place among the saves of that flag, counted from one.
        at: usize,
        /// The form the flag takes.
        shape: &'static str,
    },
    /// Two saves would write one name.
    #[error("start component {:?} would be saved twice; give each save its own name", .name.as_str())]
    NameTwice {
        /// The name named twice.
        name: ProfileName,
    },
    /// `--save-component` names a place the start profile does not have.
    #[error(
        "--save-component names place {place}, and the start profile has {places}; places are \
         counted from one, in the order the profile lists its components"
    )]
    NoPlace {
        /// The place named.
        place: usize,
        /// How many places the profile has.
        places: usize,
    },
    /// `--save-component` names a place that `--drop` takes out.
    #[error("--save-component names place {place}, which --drop takes out")]
    PlaceDropped {
        /// The place named.
        place: usize,
    },
    /// A save would write a name a row already holds, and `--replace` was not given. A save
    /// for a project counts a row of the repository file and of the user's rows too: its row
    /// would stand in their place in this project.
    #[error(
        "a start {row} named {:?} already exists in {}; give --replace to replace it",
        .name.as_str(),
        .home.label()
    )]
    Taken {
        /// The kind of row: `component` or `profile`.
        row: &'static str,
        /// The name taken.
        name: ProfileName,
        /// Where the row of that name was found.
        home: RowHome,
    },
    /// `--save-profile` names a start profile that agent types start with, and `--replace`
    /// was not given.
    #[error(
        "start profile {:?} already exists, and agent types {} start with it; give --replace \
         to replace it for them too",
        .name.as_str(),
        .types.join(", ")
    )]
    NamedByTypes {
        /// The profile's name.
        name: ProfileName,
        /// Every agent type that names it, ascending.
        types: Vec<String>,
    },
}

/// The form of a `--save-profile` save.
const SAVE_PROFILE_SHAPE: &str = "a start profile's name that does not look like a key value";

/// The form of a `--save-component` save.
const SAVE_COMPONENT_SHAPE: &str = "<place>:<name>, a place counted from one and a start \
                                    component's name that does not look like a key value";

/// A name a save writes: a row name, exactly as typed, that does not look like a key value.
fn save_name(raw: &str) -> Option<ProfileName> {
    if key_like(raw).is_some() {
        return None;
    }
    ProfileName::parse(raw).ok().filter(|n| n.as_str() == raw)
}

impl CallSave {
    /// Whether nothing is to be saved.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.profile.is_none() && self.components.is_empty()
    }

    /// The saves this holds, each checked for its form.
    ///
    /// # Errors
    /// [`CallSaveError::Shape`] for a save not in its flag's form, a name that looks like a key
    /// value too; [`CallSaveError::NameTwice`] for one name two `--save-component` saves give.
    /// A component and the profile may share a name: they are rows of two tables.
    pub fn read(&self) -> Result<SaveAsk, CallSaveError> {
        let profile = self
            .profile
            .as_deref()
            .map(|raw| {
                save_name(raw).ok_or(CallSaveError::Shape {
                    flag: "save-profile",
                    at: 1,
                    shape: SAVE_PROFILE_SHAPE,
                })
            })
            .transpose()?;
        let mut components: Vec<(usize, ProfileName)> = Vec::with_capacity(self.components.len());
        for (at, raw) in self.components.iter().enumerate() {
            let (place, name) = raw
                .split_once(':')
                .and_then(|(place, name)| Some((counted(place)?, save_name(name)?)))
                .ok_or(CallSaveError::Shape {
                    flag: "save-component",
                    at: at + 1,
                    shape: SAVE_COMPONENT_SHAPE,
                })?;
            if components.iter().any(|(_, taken)| *taken == name) {
                return Err(CallSaveError::NameTwice { name });
            }
            components.push((place, name));
        }
        Ok(SaveAsk {
            profile,
            components,
            replace: self.replace,
            user: self.user,
        })
    }
}

/// One row a save wrote.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SavedRow {
    /// The row's name.
    pub name: ProfileName,
    /// Whether a row of that name was replaced: for a project, a row of the project, the
    /// repository file or the user's rows that the saved row now stands in place of.
    pub replaced: bool,
    /// The project the row was saved for, by its key ([`crate::StartScope::project_key`]);
    /// `None` for the user's rows.
    pub project: Option<String>,
}

/// What a save of an edited call wrote, in one transaction.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallSaved {
    /// Each start component written, in the order written.
    pub components: Vec<SavedRow>,
    /// The start profile written, when one was asked for.
    pub profile: Option<SavedRow>,
}

impl CallSaved {
    /// One line a person reads for each row written, components first, each naming the
    /// project it was saved for.
    #[must_use]
    pub fn lines(&self) -> Vec<String> {
        let line = |row: &'static str, saved: &SavedRow| {
            let done = if saved.replaced { "replaced" } else { "saved" };
            let name = saved.name.as_str();
            match &saved.project {
                Some(project) => format!("{done} start {row} {name:?} for project {project}"),
                None => format!("{done} start {row} {name:?} in the user's rows"),
            }
        };
        self.components
            .iter()
            .map(|saved| line("component", saved))
            .chain(self.profile.iter().map(|saved| line("profile", saved)))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call() -> LaunchCall {
        LaunchCall::default()
    }

    /// Each change is read into its place, word and text, counted from one as typed.
    ///
    /// Red: in `counted`, drop `.filter(|n| *n > 0)`, and place 0 is read.
    #[test]
    fn each_change_is_read_in_its_form() {
        let asked = LaunchCall {
            model: Some("claude-opus-5-5".to_owned()),
            set: vec!["A=1".to_owned(), "B=$HOME/x".to_owned()],
            unset: vec!["C".to_owned()],
            uses: vec!["2=claude-model".to_owned()],
            words: vec!["1.1=claude".to_owned()],
            adds: vec!["4=channel".to_owned()],
            drops: vec!["3".to_owned()],
            ..call()
        };
        let edits = asked.edits().expect("every change is in its form");
        assert_eq!(edits.model.as_deref(), Some("claude-opus-5-5"));
        assert_eq!(
            edits.set,
            [
                ("A".to_owned(), "A=1".to_owned()),
                ("B".to_owned(), "B=$HOME/x".to_owned())
            ]
        );
        assert_eq!(edits.unset, ["C"]);
        assert_eq!(edits.uses[0].0, 2);
        assert_eq!(edits.uses[0].1.as_str(), "claude-model");
        assert_eq!(edits.words, [(1, 1, "claude".to_owned())]);
        assert_eq!(edits.adds[0].0, 4);
        assert_eq!(edits.drops, [3]);
        assert!(call().edits().expect("no change").is_empty());

        for (bad, flag) in [
            (
                LaunchCall {
                    drops: vec!["0".to_owned()],
                    ..call()
                },
                "drop",
            ),
            (
                LaunchCall {
                    drops: vec!["x".to_owned()],
                    ..call()
                },
                "drop",
            ),
            (
                LaunchCall {
                    uses: vec!["2".to_owned()],
                    ..call()
                },
                "use",
            ),
            (
                LaunchCall {
                    adds: vec!["=c".to_owned()],
                    ..call()
                },
                "add",
            ),
            (
                LaunchCall {
                    words: vec!["1=x".to_owned()],
                    ..call()
                },
                "word",
            ),
            (
                LaunchCall {
                    words: vec!["1.1=".to_owned()],
                    ..call()
                },
                "word",
            ),
            (
                LaunchCall {
                    set: vec!["A".to_owned()],
                    ..call()
                },
                "set",
            ),
            (
                LaunchCall {
                    set: vec!["A=$(date)".to_owned()],
                    ..call()
                },
                "set",
            ),
            (
                LaunchCall {
                    set: vec!["1A=1".to_owned()],
                    ..call()
                },
                "set",
            ),
            (
                LaunchCall {
                    unset: vec!["A=1".to_owned()],
                    ..call()
                },
                "unset",
            ),
        ] {
            let refused = bad.edits().expect_err(flag);
            assert!(
                matches!(&refused, CallEditError::Shape { flag: f, at: 1, .. } if *f == flag),
                "{refused:?}"
            );
            assert!(
                refused
                    .to_string()
                    .starts_with(&format!("--{flag} number 1 is not "))
            );
        }
    }

    /// One place, word or variable changed twice, a word of a dropped place and a bad model
    /// are refused, naming what clashes.
    ///
    /// Red: in `LaunchCall::edits`, drop the `windows(2)` check, and the place changed twice
    /// passes.
    #[test]
    fn a_change_that_clashes_with_another_is_refused() {
        let twice = LaunchCall {
            uses: vec!["2=a".to_owned()],
            drops: vec!["2".to_owned()],
            ..call()
        };
        assert_eq!(twice.edits(), Err(CallEditError::PlaceTwice { place: 2 }));
        let dropped = LaunchCall {
            words: vec!["2.1=x".to_owned()],
            drops: vec!["2".to_owned()],
            ..call()
        };
        assert_eq!(
            dropped.edits(),
            Err(CallEditError::WordOnDropped { place: 2 })
        );
        let word_twice = LaunchCall {
            words: vec!["2.1=x".to_owned(), "2.1=y".to_owned()],
            ..call()
        };
        assert_eq!(
            word_twice.edits(),
            Err(CallEditError::WordTwice { place: 2, word: 1 })
        );
        let name_twice = LaunchCall {
            set: vec!["A=1".to_owned()],
            unset: vec!["A".to_owned()],
            ..call()
        };
        assert_eq!(
            name_twice.edits(),
            Err(CallEditError::NameTwice {
                name: "A".to_owned()
            })
        );
        let model = LaunchCall {
            model: Some("--x".to_owned()),
            ..call()
        };
        assert_eq!(
            model.edits(),
            Err(CallEditError::Model {
                reason: "starts with a dash"
            })
        );
    }

    /// Each refusal the person reads is whole prose: no run of spaces inside it, and every
    /// form it names in full.
    ///
    /// Red: in `CallEditError::NoPlace`'s message, take out the `\` at the end of its first
    /// line, and the message holds the source's indent.
    #[test]
    fn a_refusal_reads_as_one_line_of_prose() {
        assert_eq!(
            CallEditError::NoPlace {
                flag: "drop",
                place: 9,
                places: 8
            }
            .to_string(),
            "--drop names place 9, and the start profile has 8; places are counted from one, in \
             the order the profile lists its components"
        );
        assert_eq!(
            CallEditError::NoWord {
                place: 2,
                word: 5,
                words: 3
            }
            .to_string(),
            "--word names word 5 of place 2, and the component there has 3 words; words are \
             counted from one"
        );
        let shape = |call: LaunchCall| call.edits().expect_err("a bad form").to_string();
        assert_eq!(
            shape(LaunchCall {
                set: vec!["A".to_owned()],
                ..call()
            }),
            "--set number 1 is not NAME=VALUE, a shell variable name and a value of letters, \
             digits and _ . / : , + @ -, which may start with $HOME"
        );
        assert_eq!(
            shape(LaunchCall {
                uses: vec!["2".to_owned()],
                ..call()
            }),
            "--use number 1 is not <place>=<component>, a place counted from one and a stored \
             start component's name"
        );
        assert_eq!(
            shape(LaunchCall {
                words: vec!["1=x".to_owned()],
                ..call()
            }),
            "--word number 1 is not <place>.<word>=<text>, a place and a word counted from one \
             and the word's new text, not empty"
        );
        for refused in [
            CallEditError::NoPlace {
                flag: "use",
                place: 1,
                places: 0,
            },
            CallEditError::NoWord {
                place: 1,
                word: 1,
                words: 0,
            },
        ] {
            assert!(!refused.to_string().contains("  "), "{refused}");
        }
    }

    /// A saved start's call replaces each part of the kept call it gives, whole, and keeps each
    /// part it leaves out; a reset leaves the kept call out.
    ///
    /// Red: in `LaunchCall::over`, drop `|| self.changes_places()`, and the new `--use` is
    /// lost.
    #[test]
    fn a_saved_starts_call_replaces_the_parts_it_gives() {
        let kept = LaunchCall {
            profile: Some("codex".to_owned()),
            model: Some("m1".to_owned()),
            set: vec!["A=1".to_owned()],
            drops: vec!["3".to_owned()],
            ..call()
        };
        assert_eq!(call().over(&kept), kept, "no change keeps the kept call");
        let model = LaunchCall {
            model: Some("m2".to_owned()),
            ..call()
        };
        assert_eq!(
            model.over(&kept),
            LaunchCall {
                model: Some("m2".to_owned()),
                ..kept.clone()
            },
            "a model alone keeps the before text and the place changes"
        );
        let places = LaunchCall {
            uses: vec!["2=x".to_owned()],
            ..call()
        };
        assert_eq!(
            places.over(&kept),
            LaunchCall {
                uses: vec!["2=x".to_owned()],
                drops: Vec::new(),
                ..kept.clone()
            },
            "a place change replaces every kept place change"
        );
        let reset = LaunchCall {
            reset: true,
            model: Some("m3".to_owned()),
            ..call()
        };
        let fresh = reset.over(&kept);
        assert_eq!(
            fresh,
            LaunchCall {
                model: Some("m3".to_owned()),
                ..call()
            }
        );
        assert!(!fresh.reset);
        assert!(kept.changes_places() && !model.changes_places());
    }

    /// A kept call reads back with its layout; a kept call that changes no place has none.
    ///
    /// Red: drop `#[serde(default, ...)]` from `KeptCall::layout`, and the call with no
    /// layout does not read.
    #[test]
    fn a_kept_call_reads_back_with_its_layout() {
        let kept = KeptCall {
            call: LaunchCall {
                drops: vec!["2".to_owned()],
                ..call()
            },
            layout: Some(CallLayout(vec![PlaceStamp {
                component: "claude-program".to_owned(),
                updated_at: "2026-01-01T00:00:00Z".to_owned(),
            }])),
        };
        let json = serde_json::to_string(&kept).expect("json");
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&json).expect("json"),
            serde_json::json!({
                "call": {"drop": ["2"]},
                "layout": [{"component": "claude-program", "updated_at": "2026-01-01T00:00:00Z"}]
            })
        );
        assert_eq!(
            serde_json::from_str::<KeptCall>(&json).expect("reads"),
            kept
        );
        let plain: KeptCall = serde_json::from_str(r#"{"call":{"model":"m"}}"#).expect("no layout");
        assert_eq!(plain.layout, None);
        let reset = LaunchCall {
            reset: true,
            ..call()
        };
        assert_eq!(
            serde_json::to_string(&reset).expect("json"),
            "{}",
            "a reset is never kept"
        );
    }

    /// A call reads back from the JSON a record keeps, each change as typed; a call saved with
    /// fewer fields reads, and a field no call has is refused. The `Debug` form shows no text.
    ///
    /// Red: drop `#[serde(default, ...)]` from `LaunchCall::uses`, and the short call does not
    /// read.
    #[test]
    fn a_call_reads_back_from_its_json_and_its_debug_shows_no_text() {
        let asked = LaunchCall {
            profile: Some("codex".to_owned()),
            set: vec!["MADE_UP=secretish".to_owned()],
            uses: vec!["2=x".to_owned()],
            ..call()
        };
        let json = serde_json::to_string(&asked).expect("json");
        assert_eq!(
            json,
            r#"{"profile":"codex","set":["MADE_UP=secretish"],"use":["2=x"]}"#
        );
        let read: LaunchCall = serde_json::from_str(&json).expect("it reads back");
        assert_eq!(read, asked);
        let short: LaunchCall = serde_json::from_str(r#"{"model":"m"}"#).expect("a short call");
        assert_eq!(short.model.as_deref(), Some("m"));
        assert!(serde_json::from_str::<LaunchCall>(r#"{"wrap":["x"]}"#).is_err());
        assert!(!format!("{asked:?}").contains("secretish"));
        assert!(!format!("{:?}", asked.edits().expect("edits")).contains("secretish"));
    }
    /// Each save is read in its form: a profile name, and `<place>:<name>` for a component.
    /// A name that looks like a key value, a place that is not counted from one, and one name
    /// given twice are refused, naming the flag.
    ///
    /// Red: in `CallSave::read`, drop the `NameTwice` check.
    #[test]
    fn each_save_is_read_in_its_form() {
        let asked = CallSave {
            profile: Some("mine".to_owned()),
            components: vec!["6:plan-mode".to_owned(), "1:my-claude".to_owned()],
            replace: true,
            user: true,
        };
        let read = asked.read().expect("every save is in its form");
        assert_eq!(read.profile.as_ref().map(ProfileName::as_str), Some("mine"));
        let places: Vec<(usize, &str)> = read
            .components
            .iter()
            .map(|(place, name)| (*place, name.as_str()))
            .collect();
        assert_eq!(places, [(6, "plan-mode"), (1, "my-claude")]);
        assert!(read.replace);
        assert!(read.user);
        assert!(CallSave::default().is_empty());
        assert!(!asked.is_empty());

        for (bad, flag) in [
            (vec!["0:x"], "--save-component number 1"),
            (vec!["x"], "--save-component number 1"),
            (vec!["1:x", "two:y"], "--save-component number 2"),
            (vec!["1:"], "--save-component number 1"),
        ] {
            let call = CallSave {
                components: bad.iter().map(|s| (*s).to_owned()).collect(),
                ..CallSave::default()
            };
            let refused = call.read().expect_err(flag).to_string();
            assert!(refused.starts_with(flag), "{refused}");
        }
        let key = CallSave {
            profile: Some(format!("sk-ant-{}", "FAKEfake".repeat(3))),
            ..CallSave::default()
        };
        let refused = key.read().expect_err("a key-like name").to_string();
        assert!(refused.starts_with("--save-profile number 1"), "{refused}");
        assert!(!refused.contains("sk-ant"), "{refused}");
        let twice = CallSave {
            components: vec!["1:x".to_owned(), "2:x".to_owned()],
            ..CallSave::default()
        };
        assert!(matches!(
            twice.read(),
            Err(CallSaveError::NameTwice { name }) if name.as_str() == "x"
        ));
    }
}
