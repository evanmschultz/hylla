//! Pure admission and expansion of a launch declaration. No process or store access.

use thiserror::Error;

use crate::key_shape::{KeyRule, key_like};

const VALUE_LIMIT: usize = 65_536;
const TOTAL_LIMIT: usize = 262_144;
const WRAPPER: [&str; 4] = [
    "/bin/sh",
    "-c",
    "if ! (set -o pipefail) 2>/dev/null; then printf '%s\\n' 'launcher requires pipefail' >&2; exit 1; fi\nset -e\nset -o pipefail\nhylla_setup() { eval \"$1\"; }\nhylla_setup \"$1\"\nshift\nexec \"$@\"",
    "hylla-launch",
];

#[derive(Clone, Copy)]
pub enum Part<'a> {
    Text(&'a str),
    Slot(&'a str),
}

pub type Argument<'a> = &'a [Part<'a>];

pub struct Component<'a> {
    pub optional: bool,
    pub words: &'a [Argument<'a>],
}

pub struct Template<'a> {
    pub before: &'a str,
    pub components: &'a [Component<'a>],
}

macro_rules! slots {
    ($($field:ident => $name:literal),+ $(,)?) => {
        #[derive(Default)]
        pub struct Values<'a> {
            $(pub $field: Option<&'a str>,)+
        }

        impl<'a> Values<'a> {
            fn get(&self, name: &str) -> Option<&'a str> {
                match name {
                    $($name => self.$field,)+
                    _ => None,
                }
            }

            fn validate(&self) -> Result<(), ArgumentError> {
                $(if let Some(s) = self.$field {
                    let at = Location::Value($name);
                    if s.len() > VALUE_LIMIT {
                        return Err(at.error(Failure::ValueSize));
                    }
                    check_text(s, at)?;
                })+
                Ok(())
            }
        }

        const NAMES: &[&str] = &[$($name),+];
        const MARKERS: &[&str] = &[$(concat!("{", $name, "}")),+];
    };
}

slots! {
    name => "name", id => "id", agent_type => "type", type_id => "type_id",
    start_folder => "start_folder", working_folder => "working_folder", model => "model",
    settings_file => "settings_file", board_config => "board_config",
    prompt => "prompt",
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Location {
    Before,
    Argument(usize, usize),
    Part(usize, usize, usize),
    Value(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Failure {
    Program,
    Nul,
    SetupText,
    UnknownSlot,
    Missing,
    PromptPosition,
    ValueSize,
    TotalSize,
    /// A text, or a slot name, looks like a key value. The rule holds no text.
    KeyLike(KeyRule),
}

#[derive(Debug, Error, PartialEq, Eq)]
#[error("launcher arguments: {failure:?} at {location:?}")]
pub struct ArgumentError {
    pub location: Location,
    pub failure: Failure,
}

impl Location {
    fn error(self, failure: Failure) -> ArgumentError {
        ArgumentError {
            location: self,
            failure,
        }
    }
}

fn check_text(text: &str, at: Location) -> Result<(), ArgumentError> {
    if text.contains('\0') {
        return Err(at.error(Failure::Nul));
    }
    Ok(())
}

/// The slot bit a part sets, after its own check: a NUL in text, or a slot name
/// that is not a known slot.
fn part_mask(part: &Part<'_>, at: Location) -> Result<u16, ArgumentError> {
    match part {
        Part::Text(s) => check_text(s, at).map(|()| 0),
        Part::Slot(name) => NAMES
            .iter()
            .position(|n| n == name)
            .map(|bit| 1 << bit)
            .ok_or_else(|| at.error(Failure::UnknownSlot)),
    }
}

/// Refuses a key-like text at `at`.
fn screen(text: &str, at: Location) -> Result<(), ArgumentError> {
    if let Some(rule) = key_like(text) {
        return Err(at.error(Failure::KeyLike(rule)));
    }
    Ok(())
}

/// Screens one word for key-like text: each run of adjacent literal parts as
/// one text, since they join into one argument, each slot name on its own,
/// and the word as spelled with its slot names in place, so a key cut into a
/// text and a slot name is refused before the unknown slot is named. A run is
/// reported at its first part; the whole spelling at the word's first part.
fn screen_word(word: Argument<'_>, c: usize, w: usize) -> Result<(), ArgumentError> {
    let mut run = String::new();
    let mut spelled = String::new();
    let mut first = None;
    for (p, part) in word.iter().enumerate() {
        match part {
            Part::Text(s) => {
                first.get_or_insert(p);
                run.push_str(s);
                spelled.push_str(s);
            }
            Part::Slot(name) => {
                if let Some(first) = first.take() {
                    screen(&run, Location::Part(c, w, first))?;
                    run.clear();
                }
                screen(name, Location::Part(c, w, p))?;
                spelled.push_str(name);
            }
        }
    }
    if let Some(first) = first {
        screen(&run, Location::Part(c, w, first))?;
    }
    screen(&spelled, Location::Part(c, w, 0))
}

/// Screens every word of component `c`. Runs before every other check, so no
/// other failure, such as an unknown slot spelled with the caller's text, can
/// answer for a key-like text.
fn screen_words(words: &[Argument<'_>], c: usize) -> Result<(), ArgumentError> {
    for (w, word) in words.iter().copied().enumerate() {
        screen_word(word, c, w)?;
    }
    Ok(())
}

/// Checks the parts of words that stand alone, outside any template: a
/// key-like text first, then a NUL in text, or an unknown slot. A stored
/// component is checked by this before any profile names it.
///
/// # Errors
/// The first failing part, at `Location::Part(0, word, part)`.
pub fn check_words(words: &[Argument<'_>]) -> Result<(), ArgumentError> {
    screen_words(words, 0)?;
    for (w, word) in words.iter().enumerate() {
        for (p, part) in word.iter().enumerate() {
            part_mask(part, Location::Part(0, w, p))?;
        }
    }
    Ok(())
}

fn charge(total: &mut usize, bytes: usize, at: Location) -> Result<(), ArgumentError> {
    if bytes > TOTAL_LIMIT - *total {
        return Err(at.error(Failure::TotalSize));
    }
    *total += bytes;
    Ok(())
}

fn leading_literal_bytes<'a>(word: Argument<'a>) -> impl Iterator<Item = u8> + 'a {
    word.iter()
        .map_while(|part| match part {
            Part::Text(text) => Some(text.bytes()),
            Part::Slot(_) => None,
        })
        .flatten()
}

fn literal_separator(word: Argument<'_>) -> bool {
    word.iter().all(|part| matches!(part, Part::Text(_)))
        && leading_literal_bytes(word).eq(b"--".iter().copied())
}

fn needs_separator(word: Argument<'_>) -> bool {
    if !word.iter().any(|part| matches!(part, Part::Slot("prompt"))) {
        return false;
    }
    let mut bytes = leading_literal_bytes(word);
    if bytes.next() != Some(b'-')
        || bytes.next() != Some(b'-')
        || !bytes.next().is_some_and(|b| b.is_ascii_alphanumeric())
    {
        return true;
    }
    bytes.find(|b| !b.is_ascii_alphanumeric() && *b != b'-') != Some(b'=')
}

impl Template<'_> {
    /// Whether word `w` of place `c` is the last word of the whole line.
    fn ends_line(&self, c: usize, w: usize) -> bool {
        c + 1 == self.components.len()
            && self
                .components
                .get(c)
                .is_some_and(|place| w + 1 == place.words.len())
    }

    fn fixed_size(&self) -> Result<usize, ArgumentError> {
        let mut total = WRAPPER.iter().map(|s| s.len() + 1).sum();
        charge(&mut total, self.before.len() + 1, Location::Before)?;
        Ok(total)
    }

    /// Checks every declaration, even one that a particular fill would omit.
    /// The key screen of the before text and of every word runs first. A word
    /// that holds the first prompt needs a literal `--` before it, or is a
    /// `--flag=` word, or is the last word of the line, as a person types it,
    /// with no dash before its slot, since a filled word that starts with a
    /// dash is refused there.
    pub fn validate(&self) -> Result<(), ArgumentError> {
        screen(self.before, Location::Before)?;
        for (c, component) in self.components.iter().enumerate() {
            screen_words(component.words, c)?;
        }
        check_text(self.before, Location::Before)?;
        if self.before.contains('\r') || MARKERS.iter().any(|m| self.before.contains(*m)) {
            return Err(Location::Before.error(Failure::SetupText));
        }
        let program = self
            .components
            .first()
            .filter(|c| !c.optional)
            .and_then(|c| c.words.first())
            .copied();
        if !program.is_some_and(|word| {
            word.iter().all(|part| matches!(part, Part::Text(_)))
                && leading_literal_bytes(word)
                    .next()
                    .is_some_and(|b| b != b'-')
        }) {
            return Err(Location::Argument(0, 0).error(Failure::Program));
        }

        let mut minimum = self.fixed_size()?;
        let mut dependencies = Vec::new();
        let mut required = 0u16;
        for (c, component) in self.components.iter().enumerate() {
            let mut mask = 0u16;
            for (w, word) in component.words.iter().enumerate() {
                for (p, part) in word.iter().enumerate() {
                    mask |= part_mask(part, Location::Part(c, w, p))?;
                }
            }
            dependencies.push(mask);
            if !component.optional {
                required |= mask;
            }
        }

        let mut guards = Vec::new();
        for (c, (component, mask)) in self.components.iter().zip(dependencies).enumerate() {
            // Every successful fill has all mandatory slots. A surviving component
            // also has every one of its own slots, including slots in later words.
            let present = required | mask;
            for (w, word) in component.words.iter().enumerate() {
                let at = Location::Argument(c, w);
                let guard_survives = |needed: &u16| *needed & !present == 0;
                let dash_led = leading_literal_bytes(word).next() == Some(b'-');
                if needs_separator(word)
                    && (dash_led || !self.ends_line(c, w))
                    && !guards.iter().any(guard_survives)
                {
                    return Err(at.error(Failure::PromptPosition));
                }
                if literal_separator(word) && !guards.contains(&mask) {
                    guards.push(mask);
                }
                if mask & required == mask {
                    charge(&mut minimum, 1, at)?;
                    for part in *word {
                        if let Part::Text(s) = part {
                            charge(&mut minimum, s.len(), at)?;
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// Returns the entire argument vector, including the shell's `argv[0]`.
    /// It runs [`Self::validate`] first, so a line that was never saved is
    /// screened for key-like text too; filled values are free text and are not.
    ///
    /// # Errors
    /// The first check [`Self::words`] fails.
    pub fn argv(&self, values: &Values<'_>) -> Result<Vec<String>, ArgumentError> {
        let words = self.words(values)?;
        Ok(WRAPPER
            .into_iter()
            .chain([self.before])
            .map(str::to_owned)
            .chain(words.into_iter().map(|(_, word)| word))
            .collect())
    }

    /// Returns the words that follow the before text, each with the index of
    /// the place it came from, and no wrapper: the call as a person types it.
    /// An optional place whose slot has no value is left out. It runs
    /// [`Self::validate`] first. A first prompt with no `--` before it may
    /// stand only as the last word, and its filled word may not start with a
    /// dash, so no value turns into a flag.
    ///
    /// # Errors
    /// The first failing check, a missing value, a size limit, or
    /// [`Failure::PromptPosition`] for an unguarded prompt that starts with a dash.
    pub fn words(&self, values: &Values<'_>) -> Result<Vec<(usize, String)>, ArgumentError> {
        self.validate()?;
        values.validate()?;
        let mut total = self.fixed_size()?;
        let mut out = Vec::new();
        let mut separated = false;
        'component: for (c, component) in self.components.iter().enumerate() {
            for (w, word) in component.words.iter().enumerate() {
                for (p, part) in word.iter().enumerate() {
                    if let Part::Slot(name) = part
                        && values.get(name).is_none()
                    {
                        if component.optional {
                            continue 'component;
                        }
                        return Err(Location::Part(c, w, p).error(Failure::Missing));
                    }
                }
            }
            for (w, word) in component.words.iter().enumerate() {
                let at = Location::Argument(c, w);
                let unguarded = !separated && needs_separator(word);
                if unguarded && !self.ends_line(c, w) {
                    return Err(at.error(Failure::PromptPosition));
                }
                charge(&mut total, 1, at)?;
                let mut arg = String::new();
                for part in *word {
                    let text = match part {
                        Part::Text(s) => *s,
                        Part::Slot(name) => {
                            values.get(name).ok_or_else(|| at.error(Failure::Missing))?
                        }
                    };
                    charge(&mut total, text.len(), at)?;
                    arg.push_str(text);
                }
                if unguarded && arg.starts_with('-') {
                    return Err(at.error(Failure::PromptPosition));
                }
                out.push((c, arg));
                separated |= literal_separator(word);
            }
        }
        Ok(out)
    }
}
