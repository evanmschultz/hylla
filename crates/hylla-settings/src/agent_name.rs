//! An agent's readable name, from its type's naming rule, and its short id.
//!
//! A naming rule is a template with slots from a closed list: `{type}` (the type's name) and
//! `{n}` (the smallest whole number from 1 that gives a name no living agent holds). Two living
//! agents never hold one name, because messages go to that name. A short id is six lowercase
//! characters without look-alikes, and is never given twice.
//!
//! A name pattern has the same form with only the slot `{n}`, and says which board names it
//! matches: `orch{n}` matches `orch1` and `orch10`, as a naming rule would give them.
//!
//! Every input is an argument: this module reads no environment, no clock and no randomness
//! source. The caller keeps the names of the living agents and every id ever given, also after
//! an agent ended, and passes them in.

use std::collections::BTreeSet;
use std::fmt;

use thiserror::Error;

/// The characters of a short id: `a`-`z` and `0`-`9` without the look-alikes `0 o 1 l i`.
pub const SHORT_ID_ALPHABET: &str = "abcdefghjkmnpqrstuvwxyz23456789";

/// How many characters a short id has.
pub const SHORT_ID_LEN: usize = 6;

/// How many ids [`short_id`] builds before it gives up because every one was already given.
pub const SHORT_ID_MAX_DRAWS: u32 = 100;

/// The longest slot name a refusal names; a longer one is refused by its place.
const SLOT_ECHO_MAX: usize = 32;

/// Why a naming rule was refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NamingRuleError {
    /// The rule is empty.
    #[error("the naming rule is empty")]
    Empty,
    /// A slot is not `{type}` or `{n}`. Only a slot of at most 32 ASCII letters, digits and
    /// underscores is named here; any other is refused by its place.
    #[error("unknown slot `{{{slot}}}` in the naming rule; the slots are `{{type}}`, `{{n}}`")]
    UnknownSlot {
        /// The slot's name, without its braces.
        slot: String,
    },
    /// A slot's name is longer than 32 characters. The name is left out.
    #[error("the naming rule has a slot over {max} characters at byte {at}", max = SLOT_ECHO_MAX)]
    LongSlot {
        /// The byte offset of the slot's opening brace.
        at: usize,
    },
    /// An opening brace has no closing brace.
    #[error("the naming rule has an unclosed brace at byte {at}")]
    UnclosedBrace {
        /// The byte offset of the opening brace.
        at: usize,
    },
    /// A closing brace has no opening brace.
    #[error("the naming rule has a closing brace with no opening brace at byte {at}")]
    UnopenedBrace {
        /// The byte offset of the closing brace.
        at: usize,
    },
    /// The text holds a blank or a control character, which a name may not hold, or a slot
    /// holds a character other than an ASCII letter, digit or underscore. The character is
    /// left out.
    #[error("the naming rule has a character it may not hold there at byte {at}")]
    BadCharacter {
        /// The byte offset of the character.
        at: usize,
    },
}

/// Why a name pattern was refused.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NamePatternError {
    /// The text is not a naming rule.
    #[error(transparent)]
    Rule(#[from] NamingRuleError),
    /// The pattern holds `{type}`, which no board name fills.
    #[error("a name pattern takes only the slot `{{n}}`")]
    TypeSlot,
    /// The pattern holds `{n}` twice, so one name could be read two ways.
    #[error("a name pattern takes `{{n}}` once")]
    SecondNumber,
    /// The pattern is `{n}` alone, so it would match every name that is a number.
    #[error("a name pattern needs text besides `{{n}}`")]
    NumberAlone,
    /// The text holds a character no board name holds, so the pattern could match nothing.
    #[error("a name pattern holds only lowercase letters, digits, '-', '_' and '.'")]
    NotBoardName,
}

/// Why no readable name could be given.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum NameError {
    /// The rule has no `{n}`, and a living agent holds its one name.
    #[error("the name `{name}` is held by a living agent")]
    InUse {
        /// The name in use.
        name: String,
    },
    /// The rule has `{type}`, and the type's name is empty or holds a blank, a control
    /// character or a brace, so the name would break. The type's name is left out.
    #[error("the type's name is empty or holds a blank, a control character or a brace")]
    BadTypeName,
}

/// Why a stored naming rule gave no name.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum StoredNameError {
    /// The stored rule does not parse.
    #[error("the stored naming rule is refused: {0}")]
    Rule(#[from] NamingRuleError),
    /// The rule parsed, and no name could be given.
    #[error(transparent)]
    Name(#[from] NameError),
}

/// Why no short id could be given or read back.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ShortIdError {
    /// Every id built was already given.
    #[error("no free short id after {tries} draws")]
    NoFreeDraw {
        /// How many ids were built.
        tries: u32,
    },
    /// The text is not six characters from the short id alphabet. The text is left out.
    #[error("a short id is six characters from its alphabet")]
    Malformed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum NamePart {
    Text(String),
    Type,
    Number,
}

/// A type's naming rule, parsed and checked.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamingRule {
    parts: Vec<NamePart>,
}

impl NamingRule {
    /// Parses a rule such as `{type}-{n}` or `builder-{n}`.
    ///
    /// # Errors
    /// [`NamingRuleError`] for an empty rule, an unknown or over-long slot, an unmatched brace,
    /// a blank or control character in the text, or a character other than an ASCII letter,
    /// digit or underscore inside a slot.
    pub fn parse(raw: &str) -> Result<Self, NamingRuleError> {
        if raw.is_empty() {
            return Err(NamingRuleError::Empty);
        }
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut resume = 0;
        for (at, c) in raw.char_indices() {
            if at < resume {
                continue;
            }
            match c {
                '{' => {
                    let rest = &raw[at + 1..];
                    let Some(len) = rest.find('}') else {
                        return Err(NamingRuleError::UnclosedBrace { at });
                    };
                    let slot = &rest[..len];
                    if slot.contains('{') {
                        return Err(NamingRuleError::UnclosedBrace { at });
                    }
                    // Refused before the match so an unknown slot echoes only a short name
                    // of plain characters into the error.
                    if let Some((offset, _)) = slot
                        .char_indices()
                        .find(|(_, c)| !c.is_ascii_alphanumeric() && *c != '_')
                    {
                        return Err(NamingRuleError::BadCharacter {
                            at: at + 1 + offset,
                        });
                    }
                    let part = match slot {
                        "type" => NamePart::Type,
                        "n" => NamePart::Number,
                        slot if slot.len() > SLOT_ECHO_MAX => {
                            return Err(NamingRuleError::LongSlot { at });
                        }
                        slot => {
                            return Err(NamingRuleError::UnknownSlot {
                                slot: slot.to_owned(),
                            });
                        }
                    };
                    if !text.is_empty() {
                        parts.push(NamePart::Text(std::mem::take(&mut text)));
                    }
                    parts.push(part);
                    resume = at + len + 2;
                }
                '}' => return Err(NamingRuleError::UnopenedBrace { at }),
                c if c.is_whitespace() || c.is_control() => {
                    return Err(NamingRuleError::BadCharacter { at });
                }
                c => text.push(c),
            }
        }
        if !text.is_empty() {
            parts.push(NamePart::Text(text));
        }
        Ok(Self { parts })
    }

    /// Whether the rule holds `{n}`, so it can name many living agents at once.
    #[must_use]
    pub fn has_number(&self) -> bool {
        self.parts.contains(&NamePart::Number)
    }

    /// Whether the rule holds `{type}`, so the type's name is part of every name it gives.
    #[must_use]
    pub fn has_type(&self) -> bool {
        self.parts.contains(&NamePart::Type)
    }

    fn render(&self, type_name: &str, n: u64) -> String {
        let number = n.to_string();
        let mut out = String::new();
        for part in &self.parts {
            match part {
                NamePart::Text(text) => out.push_str(text),
                NamePart::Type => out.push_str(type_name),
                NamePart::Number => out.push_str(&number),
            }
        }
        out
    }
}

/// A board name pattern: text with at most one `{n}`, parsed and checked.
///
/// A pattern with no slot matches only its own text. With `{n}`, it matches a name whose
/// `{n}` part is a whole number from 1 written with no leading zero, as [`readable_name`]
/// writes it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamePattern {
    /// The text before `{n}`, or the whole text when there is no slot.
    head: String,
    /// The text after `{n}`; `None` when the pattern has no slot.
    tail: Option<String>,
}

impl NamePattern {
    /// Parses a pattern such as `orch{n}` or `orch`, by the naming-rule form.
    ///
    /// # Errors
    /// [`NamePatternError::Rule`] when the text is not a naming rule;
    /// [`NamePatternError::TypeSlot`] for `{type}`; [`NamePatternError::SecondNumber`] for a
    /// second `{n}`; [`NamePatternError::NumberAlone`] for `{n}` with no other text;
    /// [`NamePatternError::NotBoardName`] for text that is not board-name characters.
    pub fn parse(raw: &str) -> Result<Self, NamePatternError> {
        let rule = NamingRule::parse(raw)?;
        let mut head = String::new();
        let mut tail: Option<String> = None;
        for part in rule.parts {
            match part {
                NamePart::Text(text) => {
                    if !text.chars().all(hylla_config::is_board_name_char) {
                        return Err(NamePatternError::NotBoardName);
                    }
                    tail.as_mut().unwrap_or(&mut head).push_str(&text);
                }
                NamePart::Number if tail.is_some() => {
                    return Err(NamePatternError::SecondNumber);
                }
                NamePart::Number => tail = Some(String::new()),
                NamePart::Type => return Err(NamePatternError::TypeSlot),
            }
        }
        if head.is_empty() && tail.as_deref() == Some("") {
            return Err(NamePatternError::NumberAlone);
        }
        Ok(Self { head, tail })
    }

    /// Whether `name` is one this pattern matches. Names compare exactly.
    #[must_use]
    pub fn matches(&self, name: &str) -> bool {
        match &self.tail {
            None => name == self.head,
            Some(tail) => name
                .strip_prefix(self.head.as_str())
                .and_then(|rest| rest.strip_suffix(tail.as_str()))
                .is_some_and(fills_number),
        }
    }

    /// Whether the pattern holds `{n}`, so it can match many names.
    #[must_use]
    pub fn has_number(&self) -> bool {
        self.tail.is_some()
    }

    /// The first two names the pattern matches, for words that show what it covers; its own
    /// text alone when it has no slot. What `{n}` may be is decided by `fills_number` alone.
    #[must_use]
    pub fn examples(&self) -> Vec<String> {
        let Some(tail) = &self.tail else {
            return vec![self.head.clone()];
        };
        ["", "1", "2"]
            .into_iter()
            .filter(|n| fills_number(n))
            .take(2)
            .map(|n| format!("{}{n}{tail}", self.head))
            .collect()
    }

    /// The name the pattern gives for `n`: its own text when it has no slot.
    #[must_use]
    pub fn name_for(&self, n: u64) -> String {
        match &self.tail {
            None => self.head.clone(),
            Some(tail) => format!("{}{n}{tail}", self.head),
        }
    }
}

impl fmt::Display for NamePattern {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.head)?;
        if let Some(tail) = &self.tail {
            write!(f, "{{n}}{tail}")?;
        }
        Ok(())
    }
}

/// What `{n}` stands for in a name a pattern matches: a whole number from 1, written with no
/// leading zero, as [`readable_name`] writes it. This is the one place that says so.
fn fills_number(text: &str) -> bool {
    !text.is_empty() && !text.starts_with('0') && text.bytes().all(|b| b.is_ascii_digit())
}

/// The readable name for a new agent of a type.
///
/// `{type}` is filled with `type_name` as given. With `{n}`, the name uses the smallest whole
/// number from 1 whose name is not in `living`. `living` holds only living agents' stored names,
/// so an ended agent's name is given again. Names compare exactly.
///
/// # Errors
/// [`NameError::BadTypeName`] when the rule has `{type}` and `type_name` is empty or holds a
/// blank, a control character or a brace; a rule without `{type}` ignores `type_name`.
/// [`NameError::InUse`] when the rule has no `{n}` and `living` holds its one name.
pub fn readable_name(
    rule: &NamingRule,
    type_name: &str,
    living: &BTreeSet<String>,
) -> Result<String, NameError> {
    if rule.has_type() && !fills_a_name(type_name) {
        return Err(NameError::BadTypeName);
    }
    if !rule.has_number() {
        let name = rule.render(type_name, 0);
        return if living.contains(&name) {
            Err(NameError::InUse { name })
        } else {
            Ok(name)
        };
    }
    let mut n = 1;
    loop {
        let name = rule.render(type_name, n);
        if !living.contains(&name) {
            return Ok(name);
        }
        n += 1;
    }
}

/// Whether a type's name can fill `{type}`: a name may not be empty, and a blank, a control
/// character or a brace would break it.
fn fills_a_name(type_name: &str) -> bool {
    let breaks = |c: char| c.is_whitespace() || c.is_control() || c == '{' || c == '}';
    !type_name.is_empty() && !type_name.chars().any(breaks)
}

/// The readable name from a rule as stored: the rule is parsed first, so a stored rule that
/// does not parse gives no name.
///
/// # Errors
/// [`StoredNameError::Rule`] when `raw_rule` does not parse; [`StoredNameError::Name`] when
/// [`readable_name`] refuses.
pub fn readable_name_from_stored(
    raw_rule: &str,
    type_name: &str,
    living: &BTreeSet<String>,
) -> Result<String, StoredNameError> {
    let rule = NamingRule::parse(raw_rule)?;
    Ok(readable_name(&rule, type_name, living)?)
}

/// The name as shown: with `capital`, its first character upper-cased; without, unchanged.
#[must_use]
pub fn shown_name(name: &str, capital: bool) -> String {
    let mut chars = name.chars();
    match chars.next() {
        Some(first) if capital => first.to_uppercase().chain(chars).collect(),
        _ => name.to_owned(),
    }
}

/// An agent's short id: [`SHORT_ID_LEN`] characters from [`SHORT_ID_ALPHABET`].
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ShortId(String);

impl ShortId {
    /// Reads a stored id back.
    ///
    /// # Errors
    /// [`ShortIdError::Malformed`] when `raw` is not [`SHORT_ID_LEN`] characters from
    /// [`SHORT_ID_ALPHABET`].
    pub fn parse(raw: &str) -> Result<Self, ShortIdError> {
        let from_alphabet = raw.chars().all(|c| SHORT_ID_ALPHABET.contains(c));
        if from_alphabet && raw.chars().count() == SHORT_ID_LEN {
            Ok(Self(raw.to_owned()))
        } else {
            Err(ShortIdError::Malformed)
        }
    }

    /// The id as text.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for ShortId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// A short id not in `given`, built from calls of `draw`.
///
/// Each character is the alphabet's character at `draw() % 31`. An id already in `given` is
/// built again. This does not insert into `given`: the caller records the id.
///
/// # Errors
/// [`ShortIdError::NoFreeDraw`] after [`SHORT_ID_MAX_DRAWS`] ids that were all given.
pub fn short_id(
    given: &BTreeSet<ShortId>,
    draw: &mut impl FnMut() -> u32,
) -> Result<ShortId, ShortIdError> {
    let alphabet = SHORT_ID_ALPHABET.as_bytes();
    for _ in 0..SHORT_ID_MAX_DRAWS {
        let id: String = (0..SHORT_ID_LEN)
            .map(|_| char::from(alphabet[draw() as usize % alphabet.len()]))
            .collect();
        let id = ShortId(id);
        if !given.contains(&id) {
            return Ok(id);
        }
    }
    Err(ShortIdError::NoFreeDraw {
        tries: SHORT_ID_MAX_DRAWS,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(raw: &str) -> NamingRule {
        NamingRule::parse(raw).expect("rule parses")
    }

    fn names(list: &[&str]) -> BTreeSet<String> {
        list.iter().map(|name| (*name).to_owned()).collect()
    }

    fn lcg(seed: u64) -> impl FnMut() -> u32 {
        let mut state = seed;
        move || {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) as u32
        }
    }

    fn pattern(raw: &str) -> NamePattern {
        NamePattern::parse(raw).expect("pattern parses")
    }

    /// `{n}` in a pattern matches a whole number from 1 with no leading zero, and nothing
    /// before or after it but the pattern's own text.
    /// Red: in `fills_number`, change `!text.starts_with('0') &&` to nothing.
    #[test]
    fn name_pattern_n_matches_a_number_from_one_with_no_leading_zero() {
        let orch = pattern("orch{n}");
        let matched: Vec<&str> = [
            "orch1",
            "orch2",
            "orch10",
            "orch",
            "orch0",
            "orch02",
            "orch2x",
            "orchestra",
        ]
        .into_iter()
        .filter(|name| orch.matches(name))
        .collect();
        assert_eq!(matched, ["orch1", "orch2", "orch10"]);
        assert_eq!(orch.to_string(), "orch{n}");
        assert_eq!(pattern("b-{n}.x").name_for(3), "b-3.x");
        assert_eq!(orch.examples(), ["orch1", "orch2"]);
        assert_eq!(pattern("orch").examples(), ["orch"]);
    }

    /// Each refusal of a pattern gives its own words, past what a naming rule accepts.
    /// Red: in `NamePattern::parse`, change the `NamePart::Type` arm to
    /// `NamePart::Type => {}`.
    #[test]
    fn name_pattern_each_refusal_gives_its_words() {
        for (raw, refused, words) in [
            (
                "{type}-{n}",
                NamePatternError::TypeSlot,
                "a name pattern takes only the slot `{n}`",
            ),
            (
                "orch{n}-{n}",
                NamePatternError::SecondNumber,
                "a name pattern takes `{n}` once",
            ),
            (
                "{n}",
                NamePatternError::NumberAlone,
                "a name pattern needs text besides `{n}`",
            ),
            (
                "ORCH2",
                NamePatternError::NotBoardName,
                "a name pattern holds only lowercase letters, digits, '-', '_' and '.'",
            ),
            (
                "orch{count}",
                NamePatternError::Rule(NamingRuleError::UnknownSlot {
                    slot: "count".to_owned(),
                }),
                "unknown slot `{count}` in the naming rule; the slots are `{type}`, `{n}`",
            ),
        ] {
            let error = NamePattern::parse(raw).expect_err(raw);
            assert_eq!(
                (error.to_string(), &error),
                (words.to_owned(), &refused),
                "{raw}"
            );
        }
        assert!(
            NamingRule::parse("{type}-{n}").is_ok(),
            "the naming rule takes it"
        );
    }

    /// A pattern with no slot matches only its own text.
    /// Red: in `NamePattern::matches`, change `name == self.head` to
    /// `name.starts_with(self.head.as_str())`.
    #[test]
    fn name_pattern_with_no_slot_matches_only_itself() {
        let orch = pattern("orch");
        let matched: Vec<&str> = ["orch", "orch1", "orchestra", "or", "xorch"]
            .into_iter()
            .filter(|name| orch.matches(name))
            .collect();
        assert_eq!(matched, ["orch"]);
        assert!(!orch.has_number());
        assert_eq!(orch.name_for(7), "orch");
    }

    #[test]
    fn agent_name_n_is_the_smallest_number_no_living_agent_holds() {
        let living = names(&["builder-1", "builder-3"]);
        assert_eq!(
            readable_name(&rule("{type}-{n}"), "builder", &living),
            Ok("builder-2".to_owned())
        );
    }

    #[test]
    fn agent_name_an_ended_agents_name_is_given_again() {
        let living = names(&["builder-2"]);
        assert_eq!(
            readable_name(&rule("{type}-{n}"), "builder", &living),
            Ok("builder-1".to_owned())
        );
    }

    #[test]
    fn agent_name_a_name_in_use_is_never_given_twice() {
        let naming = rule("{type}-{n}");
        let mut living = BTreeSet::new();
        let mut given = Vec::new();
        for _ in 0..5 {
            let name = readable_name(&naming, "builder", &living).expect("a free name");
            living.insert(name.clone());
            given.push(name);
        }
        assert_eq!(
            given,
            [
                "builder-1",
                "builder-2",
                "builder-3",
                "builder-4",
                "builder-5",
            ]
        );
    }

    #[test]
    fn agent_name_a_rule_without_n_refuses_a_second_living_agent() {
        let living = names(&["lead"]);
        assert_eq!(
            readable_name(&rule("lead"), "planner", &living),
            Err(NameError::InUse {
                name: "lead".to_owned()
            })
        );
    }

    #[test]
    fn agent_name_a_rule_without_n_gives_the_name_when_free() {
        let living = names(&["builder-1"]);
        assert_eq!(
            readable_name(&rule("{type}"), "planner", &living),
            Ok("planner".to_owned())
        );
    }

    #[test]
    fn agent_name_the_type_slot_is_filled_with_the_types_name_as_stored() {
        assert_eq!(
            readable_name(&rule("{type}-{n}"), "Builder", &BTreeSet::new()),
            Ok("Builder-1".to_owned())
        );
    }

    #[test]
    fn agent_name_a_rule_with_no_type_slot_parses_and_works() {
        assert_eq!(
            readable_name(&rule("builder-{n}"), "reviewer", &BTreeSet::new()),
            Ok("builder-1".to_owned())
        );
    }

    #[test]
    fn agent_name_an_unknown_slot_is_refused_with_its_name() {
        assert_eq!(
            NamingRule::parse("{type}-{count}"),
            Err(NamingRuleError::UnknownSlot {
                slot: "count".to_owned()
            })
        );
    }

    #[test]
    fn agent_name_an_unknown_slot_of_32_characters_is_refused_with_its_name() {
        let slot = "a".repeat(32);
        assert_eq!(
            NamingRule::parse(&format!("{{{slot}}}-{{n}}")),
            Err(NamingRuleError::UnknownSlot { slot })
        );
    }

    #[test]
    fn agent_name_an_unknown_slot_of_33_characters_is_refused_by_place_without_echo() {
        let slot = "a".repeat(33);
        let err = NamingRule::parse(&format!("{{type}}-{{{slot}}}"))
            .expect_err("a long slot must refuse");
        let echoed = err.to_string().contains(&slot);
        assert_eq!((err, echoed), (NamingRuleError::LongSlot { at: 7 }, false));
    }

    #[test]
    fn agent_name_a_dash_or_non_ascii_letter_in_a_slot_is_refused_by_place_without_echo() {
        let dash = NamingRule::parse("{my-slot}").expect_err("a dash must refuse");
        let accent = NamingRule::parse("{né}").expect_err("a non-ASCII letter must refuse");
        let echoed = (
            dash.to_string().contains("my-slot"),
            accent.to_string().contains('é'),
        );
        assert_eq!(
            (dash, accent, echoed),
            (
                NamingRuleError::BadCharacter { at: 3 },
                NamingRuleError::BadCharacter { at: 2 },
                (false, false),
            )
        );
    }

    #[test]
    fn agent_name_an_unclosed_brace_is_refused_with_its_place() {
        assert_eq!(
            NamingRule::parse("{type}-{n"),
            Err(NamingRuleError::UnclosedBrace { at: 7 })
        );
    }

    #[test]
    fn agent_name_a_doubled_brace_is_refused_as_unclosed() {
        assert_eq!(
            NamingRule::parse("{{n}}"),
            Err(NamingRuleError::UnclosedBrace { at: 0 })
        );
    }

    #[test]
    fn agent_name_a_stray_closing_brace_is_refused() {
        assert_eq!(
            NamingRule::parse("builder}-{n}"),
            Err(NamingRuleError::UnopenedBrace { at: 7 })
        );
    }

    #[test]
    fn agent_name_an_empty_rule_is_refused() {
        assert_eq!(NamingRule::parse(""), Err(NamingRuleError::Empty));
    }

    #[test]
    fn agent_name_a_blank_in_a_rule_is_refused() {
        assert_eq!(
            NamingRule::parse("my builder-{n}"),
            Err(NamingRuleError::BadCharacter { at: 2 })
        );
    }

    #[test]
    fn agent_name_a_blank_or_control_character_in_a_slot_is_refused_without_echo() {
        assert_eq!(
            (
                NamingRule::parse("{my slot}-{n}"),
                NamingRule::parse("{a\nb}"),
            ),
            (
                Err(NamingRuleError::BadCharacter { at: 3 }),
                Err(NamingRuleError::BadCharacter { at: 2 }),
            )
        );
    }

    #[test]
    fn agent_name_short_id_is_six_characters_from_the_alphabet() {
        let mut script = [0_u32, 1, 2, 30, 31, 62].into_iter();
        let mut draw = || script.next().expect("a scripted draw");
        assert_eq!(
            short_id(&BTreeSet::new(), &mut draw),
            Ok(ShortId("abc9aa".to_owned()))
        );

        let id = short_id(&BTreeSet::new(), &mut lcg(7)).expect("a free id");
        let outside: String = id
            .as_str()
            .chars()
            .filter(|c| !SHORT_ID_ALPHABET.contains(*c))
            .collect();
        assert_eq!(
            (id.as_str().chars().count(), outside),
            (SHORT_ID_LEN, String::new())
        );
    }

    #[test]
    fn agent_name_the_alphabet_has_31_characters_and_no_look_alikes() {
        let look_alikes: String = SHORT_ID_ALPHABET
            .chars()
            .filter(|c| "0o1li".contains(*c))
            .collect();
        assert_eq!(
            (SHORT_ID_ALPHABET.chars().count(), look_alikes),
            (31, String::new())
        );
    }

    #[test]
    fn agent_name_short_id_draws_again_when_the_draw_was_given() {
        let taken = short_id(&BTreeSet::new(), &mut || 0_u32).expect("a free id");
        let given = BTreeSet::from([taken]);
        let mut script = [0_u32, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1].into_iter();
        let mut draw = || script.next().expect("a scripted draw");
        assert_eq!(
            short_id(&given, &mut draw),
            Ok(ShortId("bbbbbb".to_owned()))
        );
    }

    #[test]
    fn agent_name_short_id_never_repeats_across_10000_calls() {
        let mut draw = lcg(42);
        let mut given = BTreeSet::new();
        for _ in 0..10_000 {
            let id = short_id(&given, &mut draw).expect("a free id");
            given.insert(id);
        }
        assert_eq!(given.len(), 10_000);
    }

    #[test]
    fn agent_name_short_id_stops_when_every_draw_is_taken() {
        let taken = short_id(&BTreeSet::new(), &mut || 0_u32).expect("a free id");
        let given = BTreeSet::from([taken]);
        let mut calls = 0_u32;
        let mut draw = || {
            calls += 1;
            0_u32
        };
        let result = short_id(&given, &mut draw);
        assert_eq!(
            (result, calls),
            (Err(ShortIdError::NoFreeDraw { tries: 100 }), 600)
        );
    }

    #[test]
    fn agent_name_shown_name_has_a_capital_when_on_and_none_when_off() {
        let on = shown_name("builder-1", true);
        let off = shown_name("builder-1", false);
        assert_eq!((on, off), ("Builder-1".to_owned(), "builder-1".to_owned()));
    }

    #[test]
    fn agent_name_shown_name_of_an_empty_name_is_empty() {
        assert_eq!(shown_name("", true), String::new());
    }

    #[test]
    fn agent_name_short_id_parse_reads_a_given_id_back() {
        let id = short_id(&BTreeSet::new(), &mut lcg(9)).expect("a free id");
        assert_eq!(ShortId::parse(id.as_str()), Ok(id));
    }

    #[test]
    fn agent_name_short_id_parse_refuses_a_wrong_length_or_character() {
        for bad in [
            "", "abcde", "abcdefg", "abcde0", "abcdeo", "abcde1", "abcdel", "abcdei", "ABCDEF",
            "abcd f", "abcdé",
        ] {
            assert_eq!(ShortId::parse(bad), Err(ShortIdError::Malformed), "{bad:?}");
        }
    }

    #[test]
    fn agent_name_a_bad_type_name_is_refused_when_the_rule_has_type() {
        let naming = rule("{type}-{n}");
        for bad in [
            "",
            "my type",
            "tab\there",
            "end\n",
            "bell\u{7}",
            "{n}",
            "a}b",
        ] {
            assert_eq!(
                readable_name(&naming, bad, &BTreeSet::new()),
                Err(NameError::BadTypeName),
                "{bad:?}"
            );
        }
        assert_eq!(
            readable_name(&rule("{type}"), "", &BTreeSet::new()),
            Err(NameError::BadTypeName)
        );
    }

    #[test]
    fn agent_name_a_rule_without_type_ignores_the_type_name() {
        for ignored in ["", "my type", "a}b"] {
            assert_eq!(
                readable_name(&rule("builder-{n}"), ignored, &BTreeSet::new()),
                Ok("builder-1".to_owned()),
                "{ignored:?}"
            );
        }
    }

    #[test]
    fn agent_name_a_stored_rule_that_does_not_parse_gives_no_name() {
        assert_eq!(
            readable_name_from_stored("{type}-{count}", "builder", &BTreeSet::new()),
            Err(StoredNameError::Rule(NamingRuleError::UnknownSlot {
                slot: "count".to_owned()
            }))
        );
        assert_eq!(
            readable_name_from_stored("", "builder", &BTreeSet::new()),
            Err(StoredNameError::Rule(NamingRuleError::Empty))
        );
    }

    #[test]
    fn agent_name_a_stored_rule_that_parses_gives_a_name() {
        assert_eq!(
            readable_name_from_stored("{type}-{n}", "builder", &names(&["builder-1"])),
            Ok("builder-2".to_owned())
        );
        assert_eq!(
            readable_name_from_stored("lead", "planner", &names(&["lead"])),
            Err(StoredNameError::Name(NameError::InUse {
                name: "lead".to_owned()
            }))
        );
    }
}
