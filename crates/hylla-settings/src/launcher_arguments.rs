//! Pure admission and expansion of a launch declaration. No process or store access.

use thiserror::Error;

use crate::key_shape::{KeyRule, key_like};

/// The most bytes one value of a start line may hold.
pub const VALUE_LIMIT: usize = 65_536;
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

/// A filled line: the words [`Template::words`] gives, how many of them are
/// wrappers, and where a caller's extra words may go.
///
/// It has no `Debug` form: a filled word may hold the first prompt, and a
/// `Debug` form ends up in logs.
pub struct Filled {
    /// Each word with the index of the place it came from.
    pub words: Vec<(usize, String)>,
    /// How many words at the start of `words` are wrapper words, which stand
    /// before the program word: see [`Template::wrappers`].
    pub wrappers: usize,
    /// The index in `words` of the first word of what guards the first prompt:
    /// the literal `--` before it; else the listed one-value flag whose value
    /// it follows; else the prompt word itself. Words put there leave the
    /// prompt where the prompt-position rule allows it. `None` when no word
    /// holds the prompt.
    pub extra_at: Option<usize>,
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
    /// The first place does not hold `claude` or `codex` as literal text,
    /// alone or after wrapper words: see [`Template::validate`].
    Program,
    Nul,
    /// The before text is not plain `NAME=value` words: see
    /// [`Template::validate`].
    SetupText,
    UnknownSlot,
    Missing,
    /// A first prompt with no literal `--` before it is not the last word of
    /// the line, starts with a dash, or does not follow the value of a flag
    /// listed as taking one value for the line's program.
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

/// The programs a start profile may run, spelled as their program word: the two Hylla knows.
pub const PROGRAMS: &[&str] = &["claude", "codex"];

/// The signs a wrapper word may hold after its first byte, besides ASCII letters, digits
/// and `_`.
const WRAPPER_SIGNS: &[u8] = b"._+-";

/// The `(program, flag)` pairs whose flag takes exactly one value, so a first prompt typed
/// right after that value is the program's prompt and no more of the flag. Each pair states
/// what the program's own documentation shows; none was measured. A flag counts only for the
/// program it is listed with.
///
/// - `claude`, `--append-system-prompt`: the Claude Code CLI reference shows one text after
///   it and then the prompt: `claude -p --append-system-prompt-file ./style.md
///   --append-system-prompt "Always reply in French" "Summarize README.md"`.
/// - `claude`, `--system-prompt`: one text replaces the system prompt instead of extending it.
const ONE_VALUE_FLAGS: &[(&str, &str)] = &[
    ("claude", "--append-system-prompt"),
    ("claude", "--system-prompt"),
];

/// The `(program, flag)` pairs that the agent type fills on its start line, so the line holds
/// each at most once: a caller's extra word may not give the flag again. A flag counts only
/// for the program it is listed with. Every entry is a flag the type's model fills, as the
/// words of [`RepeatedFlag`] say.
///
/// - `claude`, `--model`: the type's model fills it, from the `{model}` slot.
const ONCE_FLAGS: &[(&str, &str)] = &[("claude", "--model")];

/// An extra word gives again a flag that the agent type already fills on the start line.
#[derive(Debug, Error, PartialEq, Eq)]
#[error(
    "an extra word gives {flag} again, but the agent type's model already stands on the line as \
     {flag}; change the type's model with hylla_admin_agent_type_upsert instead"
)]
pub struct RepeatedFlag {
    /// The flag, as [`ONCE_FLAGS`] lists it.
    pub flag: &'static str,
}

/// Whether `word` gives `flag`: the flag alone, or `flag=` and its value.
fn gives_flag(word: &str, flag: &str) -> bool {
    word.strip_prefix(flag)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('='))
}

/// Refuses an extra word that gives a [`ONCE_FLAGS`] flag of `program` when the filled
/// `line` already gives it. `line` is the words after the program word.
///
/// # Errors
/// [`RepeatedFlag`] naming the first such flag.
pub fn check_extra_words<W: AsRef<str>, E: AsRef<str>>(
    program: &str,
    line: &[W],
    extra: &[E],
) -> Result<(), RepeatedFlag> {
    for &(listed, flag) in ONCE_FLAGS {
        if listed != program {
            continue;
        }
        let held = line.iter().any(|word| gives_flag(word.as_ref(), flag));
        if held && extra.iter().any(|word| gives_flag(word.as_ref(), flag)) {
            return Err(RepeatedFlag { flag });
        }
    }
    Ok(())
}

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
pub(crate) fn assignment_word(word: &str) -> bool {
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

/// The program `word` names: its literal text, when that is exactly one of [`PROGRAMS`].
fn program_of(word: Argument<'_>) -> Option<&'static str> {
    if !word.iter().all(|part| matches!(part, Part::Text(_))) {
        return None;
    }
    PROGRAMS
        .iter()
        .copied()
        .find(|program| leading_literal_bytes(word).eq(program.bytes()))
}

/// Whether `word` may stand before the program word as a wrapper: a plain program name.
/// It is literal text, its bytes are `[A-Za-z0-9_][A-Za-z0-9_.+-]*`, and it is not itself
/// one of [`PROGRAMS`]. A wrapper is a program that runs the words after it; Hylla starts
/// the first one and hands it the rest.
fn wrapper_word(word: Argument<'_>) -> bool {
    if !word.iter().all(|part| matches!(part, Part::Text(_))) || program_of(word).is_some() {
        return false;
    }
    let mut bytes = leading_literal_bytes(word);
    let plain = |b: u8| word_byte(b) || WRAPPER_SIGNS.contains(&b);
    bytes.next().is_some_and(word_byte) && bytes.all(plain)
}

/// Whether `word` is a literal flag that [`ONE_VALUE_FLAGS`] lists for `program`.
fn one_value_flag(program: &str, word: Argument<'_>) -> bool {
    word.iter().all(|part| matches!(part, Part::Text(_)))
        && ONE_VALUE_FLAGS
            .iter()
            .any(|(p, flag)| *p == program && leading_literal_bytes(word).eq(flag.bytes()))
}

/// Whether `words[at]` is the value of a one-value flag of `program` in its own place: the
/// word before it is a [`one_value_flag`], and it does not start with a dash.
fn value_of_one_value_flag(program: &str, words: &[Argument<'_>], at: usize) -> bool {
    let Some(flag) = at.checked_sub(1).and_then(|f| words.get(f)) else {
        return false;
    };
    let Some(value) = words.get(at) else {
        return false;
    };
    one_value_flag(program, flag) && leading_literal_bytes(value).next() != Some(b'-')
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
    /// How many wrapper words stand before the program word, and the program:
    /// the first word of the required first place that is not a [`wrapper_word`],
    /// when it is one of [`PROGRAMS`] as literal text.
    fn program_at(&self) -> Option<(usize, &'static str)> {
        let words = self.components.first().filter(|c| !c.optional)?.words;
        let wrappers = self.leading_wrappers();
        let program = words.get(wrappers).copied().and_then(program_of)?;
        Some((wrappers, program))
    }

    /// How many words at the start of the required first place are [`wrapper_word`]s,
    /// whether or not a program word follows them; 0 when there is no required first place.
    pub(crate) fn leading_wrappers(&self) -> usize {
        self.components
            .first()
            .filter(|c| !c.optional)
            .map_or(0, |c| {
                c.words.iter().take_while(|word| wrapper_word(word)).count()
            })
    }

    /// The program the first place names, alone or after wrapper words.
    fn program(&self) -> Option<&'static str> {
        self.program_at().map(|(_, program)| program)
    }

    /// How many wrapper words stand before the program word in the first place,
    /// in order; 0 when the line names no program.
    #[must_use]
    pub fn wrappers(&self) -> usize {
        self.program_at().map_or(0, |(wrappers, _)| wrappers)
    }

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
    /// the value of a one-value flag of `program`, so a prompt at `w` cannot
    /// become one more value of a flag before it. The flag and its value stand
    /// in one place, so no fill splits them. When `w` opens its place, each place
    /// before it that a fill keeping place `c` may leave out is read too,
    /// back to one that every such fill keeps. `masks` holds each place's
    /// slots; `present`, the slots every fill that keeps place `c` has.
    fn after_one_value_flag(
        &self,
        program: &str,
        c: usize,
        w: usize,
        masks: &[u16],
        present: u16,
    ) -> bool {
        if w > 0 {
            let place = self.components.get(c);
            return place.is_some_and(|place| value_of_one_value_flag(program, place.words, w - 1));
        }
        let earlier = self.components.iter().zip(masks).take(c).rev();
        for (place, mask) in earlier {
            let Some(last) = place.words.len().checked_sub(1) else {
                continue;
            };
            if !value_of_one_value_flag(program, place.words, last) {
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
    /// with `$HOME` alone or before a `/`. The first place is required. It
    /// starts with zero or more wrapper words, each a plain program name that
    /// is not one of [`PROGRAMS`] (`[A-Za-z0-9_][A-Za-z0-9_.+-]*`, as literal
    /// text), then the program word, exactly one of [`PROGRAMS`], as literal
    /// text.
    ///
    /// A word that holds the first prompt needs a literal `--` before it, or
    /// is a `--flag=` word, or is the last word of the line, as a person types
    /// it, with no dash before its slot, since a filled word that starts with
    /// a dash is refused there. Such a last word follows, in its own place or
    /// at the end of each place before it that may be left out, a value word
    /// right after a literal flag that the program's documentation shows taking
    /// exactly one value, listed for that same program: so no flag before it
    /// can take the prompt as one more value.
    ///
    /// # Errors
    /// The first failing check, at its place.
    pub fn validate(&self) -> Result<(), ArgumentError> {
        screen(self.before, Location::Before)?;
        for (c, component) in self.components.iter().enumerate() {
            screen_words(component.words, c)?;
        }
        check_text(self.before, Location::Before)?;
        check_before(self.before)?;
        let Some(program) = self.program() else {
            return Err(Location::Argument(0, 0).error(Failure::Program));
        };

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
                        || !self.after_one_value_flag(program, c, w, &dependencies, present))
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
        self.fill(values).map(|filled| filled.words)
    }

    /// Whether any place, kept or left out by a fill, holds the slot `slot`.
    #[must_use]
    pub fn holds_slot(&self, slot: &str) -> bool {
        self.components.iter().any(|component| {
            component.words.iter().any(|word| {
                word.iter()
                    .any(|part| matches!(part, Part::Slot(s) if *s == slot))
            })
        })
    }

    /// The words [`Self::words`] gives, with [`Filled::extra_at`] found in the
    /// same walk.
    ///
    /// # Errors
    /// As [`Self::words`].
    pub fn fill(&self, values: &Values<'_>) -> Result<Filled, ArgumentError> {
        self.validate()?;
        values.validate()?;
        let Some((wrappers, program)) = self.program_at() else {
            return Err(Location::Argument(0, 0).error(Failure::Program));
        };
        let mut total = self.fixed_size()?;
        let mut out = Vec::new();
        let mut emitted: Vec<Argument<'_>> = Vec::new();
        let mut first_separator = None;
        let mut extra_at = None;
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
                let unguarded = first_separator.is_none() && needs_separator(word);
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
                let here = out.len();
                let holds_prompt = word.iter().any(|part| matches!(part, Part::Slot("prompt")));
                if extra_at.is_none() && holds_prompt {
                    let flag = here
                        .checked_sub(1)
                        .filter(|value| value_of_one_value_flag(program, &emitted, *value))
                        .and_then(|value| value.checked_sub(1));
                    extra_at = Some(first_separator.or(flag).unwrap_or(here));
                }
                if first_separator.is_none() && literal_separator(word) {
                    first_separator = Some(here);
                }
                out.push((c, arg));
                emitted.push(*word);
            }
        }
        Ok(Filled {
            words: out,
            wrappers,
            extra_at,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::{ONCE_FLAGS, ONE_VALUE_FLAGS, PROGRAMS, RepeatedFlag, check_extra_words};

    /// The programs and the one-value pairs, pinned as text: any change to either list shows
    /// here in review. Control: add or drop one entry in `PROGRAMS` or `ONE_VALUE_FLAGS` and
    /// this fails.
    #[test]
    fn the_programs_and_one_value_flags_are_pinned_as_text() {
        assert_eq!(PROGRAMS.join(" "), "claude codex");
        let pairs: Vec<String> = ONE_VALUE_FLAGS
            .iter()
            .map(|(program, flag)| format!("{program} {flag}"))
            .collect();
        assert_eq!(
            pairs,
            ["claude --append-system-prompt", "claude --system-prompt"]
        );
    }

    /// An extra `--model` or `--model=` word is refused on a claude line that holds
    /// `--model`, and passes on a line that holds none, on a codex line, and as a longer flag
    /// that only starts with the same letters.
    ///
    /// Red: in `gives_flag`, change `rest.is_empty() || rest.starts_with('=')` to
    /// `rest.is_empty()`, so `--model=x` passes.
    #[test]
    fn an_extra_word_that_gives_a_filled_flag_again_is_refused() {
        let line = ["--name", "b1", "--model", "claude-fable-5-2"];
        let check = |program: &str, extra: &[&str]| check_extra_words(program, &line, extra);
        let refused = Err(RepeatedFlag { flag: "--model" });
        assert_eq!(check("claude", &["--model", "x"]), refused);
        assert_eq!(check("claude", &["--model=x"]), refused);
        assert_eq!(check("claude", &["--modelx"]), Ok(()));
        assert_eq!(check("codex", &["--model=x"]), Ok(()));
        let short = &line[..2];
        assert_eq!(check_extra_words("claude", short, &["--model=x"]), Ok(()));
        let pairs: Vec<String> = ONCE_FLAGS
            .iter()
            .map(|(program, flag)| format!("{program} {flag}"))
            .collect();
        assert_eq!(pairs, ["claude --model"]);
    }
}
