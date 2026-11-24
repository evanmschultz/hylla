//! Pure admission and expansion of a launch declaration. No process or store access.

use thiserror::Error;

use crate::key_shape::{KeyRule, key_like};

const VALUE_LIMIT: usize = 65_536;
const TOTAL_LIMIT: usize = 262_144;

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
    /// The first word is no plain command name: see [`Template::validate`].
    Program,
    Nul,
    /// The before text is not plain `NAME=value` words: see
    /// [`Template::validate`].
    SetupText,
    UnknownSlot,
    Missing,
    /// A first prompt with no literal `--` before it is not the last word of
    /// the line, starts with a dash, or does not follow the value of a flag
    /// that takes one value.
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

/// Claude Code flags that take every word after them up to the next option,
/// so a prompt typed right after one of their values becomes one more value.
/// It mirrors the variadic flags the claude adapter of `hylla-harness`
/// records in `src/adapters/claude.rs` from `claude --help` at 2.1.282, with
/// the camelCase spellings that adapter's tests name. It adds
/// `--dangerously-load-development-channels`: no probe of the pinned Claude
/// Code has settled how many values it takes, so it counts as many-valued
/// until one does.
const MANY_VALUED_FLAGS: &[&str] = &[
    "--add-dir",
    "--allowed-tools",
    "--allowedTools",
    "--betas",
    "--dangerously-load-development-channels",
    "--disallowed-tools",
    "--disallowedTools",
    "--file",
    "--mcp-config",
    "--tools",
];

/// The signs a before-text value may hold besides ASCII letters and digits.
/// Typed in an assignment word, a shell reads each as plain text: none quotes,
/// expands, globs, splits the word or ends the command. `=` is not one: zsh
/// expands a `=` after a `:` in an assignment.
const VALUE_SIGNS: &[u8] = b"_./:,+@-";

/// The one expansion a before-text value may start with, alone or before a
/// `/`. A shell neither splits nor globs an expansion in an assignment, so
/// the value stays one path under the person's own folder.
const HOME: &str = "$HOME";

fn word_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

/// Whether `word` is `NAME=value`: a shell variable name, `=`, then letters,
/// digits and [`VALUE_SIGNS`], which may start with [`HOME`].
fn assignment_word(word: &str) -> bool {
    let Some((name, value)) = word.split_once('=') else {
        return false;
    };
    let value = match value.strip_prefix(HOME) {
        Some(rest) if rest.is_empty() || rest.starts_with('/') => rest,
        Some(_) => return false,
        None => value,
    };
    let plain = |b: u8| b.is_ascii_alphanumeric() || VALUE_SIGNS.contains(&b);
    !name.is_empty()
        && !name.starts_with(|c: char| c.is_ascii_digit())
        && name.bytes().all(word_byte)
        && value.bytes().all(plain)
}

/// Refuses a before text that is neither empty nor [`assignment_word`]s
/// joined by single spaces. Typed in front of the program word, anything else
/// runs as a command of its own or makes the program word its argument.
fn check_before(before: &str) -> Result<(), ArgumentError> {
    if before.is_empty() || before.split(' ').all(assignment_word) {
        return Ok(());
    }
    Err(Location::Before.error(Failure::SetupText))
}

/// Shell builtins, precommand modifiers and reserved words of sh, bash and zsh
/// that a plain command name could spell. Typed first, each reads the words
/// after it as shell code or as a command of its own, so the prompt could run
/// as shell, or it is syntax and no program starts.
const SHELL_WORDS: &[&str] = &[
    ".",
    "builtin",
    "case",
    "command",
    "coproc",
    "declare",
    "do",
    "done",
    "elif",
    "else",
    "esac",
    "eval",
    "exec",
    "export",
    "fc",
    "fi",
    "for",
    "foreach",
    "function",
    "if",
    "in",
    "let",
    "local",
    "noglob",
    "nocorrect",
    "readonly",
    "repeat",
    "select",
    "source",
    "then",
    "time",
    "trap",
    "typeset",
    "until",
    "while",
];

/// Whether `word` is a plain command name: literal text of ASCII letters,
/// digits, `.`, `_`, `-` and `/` that does not start with a dash and is
/// none of [`SHELL_WORDS`]. Typed after the before text, a `=` would make it
/// one more assignment and the next word the command, and any other sign is
/// shell syntax.
fn program_word(word: Argument<'_>) -> bool {
    let literal = word.iter().all(|part| matches!(part, Part::Text(_)));
    let name: Vec<u8> = leading_literal_bytes(word).collect();
    let plain = |b: &u8| b.is_ascii_alphanumeric() || b"._-/".contains(b);
    let shell = SHELL_WORDS.iter().any(|w| w.as_bytes() == name);
    literal && name.first().is_some_and(|b| *b != b'-') && name.iter().all(plain) && !shell
}

/// Whether `word` is a literal option that takes one value: it starts with a
/// dash, is no `-` or `--`, holds no `=` and is not in [`MANY_VALUED_FLAGS`].
fn one_value_flag(word: Argument<'_>) -> bool {
    if !word.iter().all(|part| matches!(part, Part::Text(_))) {
        return false;
    }
    let flag: Vec<u8> = leading_literal_bytes(word).collect();
    let many = MANY_VALUED_FLAGS.iter().any(|f| f.as_bytes() == flag);
    flag.len() > 1 && flag.starts_with(b"-") && flag != b"--" && !flag.contains(&b'=') && !many
}

/// Whether `words[at]` is the value of a one-value flag in its own place: the
/// word before it is a [`one_value_flag`], and it does not start with a dash.
fn value_of_one_value_flag(words: &[Argument<'_>], at: usize) -> bool {
    let Some(flag) = at.checked_sub(1).and_then(|f| words.get(f)) else {
        return false;
    };
    let Some(value) = words.get(at) else {
        return false;
    };
    one_value_flag(flag) && leading_literal_bytes(value).next() != Some(b'-')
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
        let mut total = 0;
        charge(&mut total, self.before.len() + 1, Location::Before)?;
        Ok(total)
    }

    /// Whether the word typed right before word `w` of place `c` is always
    /// the value of a one-value flag, so a prompt at `w` cannot become one
    /// more value of a flag before it. The flag and its value stand in one
    /// place, so no fill splits them. When `w` opens its place, each place
    /// before it that a fill keeping place `c` may leave out is read too,
    /// back to one that every such fill keeps. `masks` holds each place's
    /// slots; `present`, the slots every fill that keeps place `c` has.
    fn after_one_value_flag(&self, c: usize, w: usize, masks: &[u16], present: u16) -> bool {
        if w > 0 {
            let place = self.components.get(c);
            return place.is_some_and(|place| value_of_one_value_flag(place.words, w - 1));
        }
        let earlier = self.components.iter().zip(masks).take(c).rev();
        for (place, mask) in earlier {
            let Some(last) = place.words.len().checked_sub(1) else {
                continue;
            };
            if !value_of_one_value_flag(place.words, last) {
                return false;
            }
            if *mask & !present == 0 {
                return true;
            }
        }
        false
    }

    /// Checks every declaration, even one that a particular fill would omit.
    /// The key screen of the before text and of every word runs first.
    ///
    /// The before text is empty or `NAME=value` words joined by single
    /// spaces: `NAME` is ASCII letters, digits and `_`, not led by a digit;
    /// `value` is ASCII letters, digits and `_ . / : , + @ -`, and may start
    /// with `$HOME` alone or before a `/`. The first place is required and
    /// its first word is a plain command name: literal ASCII letters, digits,
    /// `. _ - /`, not led by a dash, and no shell builtin or reserved word that
    /// reads the words after it as code or as a command.
    ///
    /// A word that holds the first prompt needs a literal `--` before it, or
    /// is a `--flag=` word, or is the last word of the line, as a person types
    /// it, with no dash before its slot, since a filled word that starts with
    /// a dash is refused there. Such a last word follows, in its own place or
    /// at the end of each place before it that may be left out, a value word
    /// right after a literal flag that takes one value: so no flag before it
    /// can take the prompt as one more value.
    pub fn validate(&self) -> Result<(), ArgumentError> {
        screen(self.before, Location::Before)?;
        for (c, component) in self.components.iter().enumerate() {
            screen_words(component.words, c)?;
        }
        check_text(self.before, Location::Before)?;
        check_before(self.before)?;
        let program = self
            .components
            .first()
            .filter(|c| !c.optional)
            .and_then(|c| c.words.first())
            .copied();
        if !program.is_some_and(program_word) {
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
        let places = self.components.iter().zip(dependencies.iter().copied());
        for (c, (component, mask)) in places.enumerate() {
            // Every successful fill has all mandatory slots. A surviving component
            // also has every one of its own slots, including slots in later words.
            let present = required | mask;
            for (w, word) in component.words.iter().enumerate() {
                let at = Location::Argument(c, w);
                let guard_survives = |needed: &u16| *needed & !present == 0;
                let dash_led = leading_literal_bytes(word).next() == Some(b'-');
                if needs_separator(word)
                    && !guards.iter().any(guard_survives)
                    && (dash_led
                        || !self.ends_line(c, w)
                        || !self.after_one_value_flag(c, w, &dependencies, present))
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

    /// Returns the words that follow the before text, each with the index of
    /// the place it came from: the call as a person types it. An optional
    /// place whose slot has no value is left out. It runs [`Self::validate`]
    /// first, so a line that was never saved is screened for key-like text
    /// too; filled values are free text and are not. A first prompt with no
    /// `--` before it may stand only as the last word, and its filled word
    /// may not start with a dash, so no value turns into a flag.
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

#[cfg(test)]
mod tests {
    use super::MANY_VALUED_FLAGS;

    /// The many-valued flags, pinned as text: any change to the list, such as
    /// one that follows the claude adapter's list, shows here in review.
    /// Control: add or drop one name in `MANY_VALUED_FLAGS` and this fails.
    #[test]
    fn the_many_valued_flags_are_pinned_as_text() {
        assert_eq!(
            MANY_VALUED_FLAGS.join(" "),
            "--add-dir --allowed-tools --allowedTools --betas \
             --dangerously-load-development-channels --disallowed-tools --disallowedTools \
             --file --mcp-config --tools"
        );
    }
}
