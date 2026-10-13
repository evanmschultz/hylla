//! Who a board write reaches: the names picked for it and the `@name`s typed
//! in its text, each turned into the one current name it means (DL-619
//! item 1, DL-438 item 5).
//!
//! A name nobody on the board has is refused, never sent silently (DL-534
//! item 7); the caller keeps the writer's text.

use hylla_settings::BoardNames;

/// Why the names a write is addressed to were refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    /// No session or person on the board has these names: every one, so the
    /// writer fixes them all at once.
    #[error("no session or person on this board is called {}", names.join(", "))]
    Unknown {
        /// Each name as given, picked names first; one typed in the text
        /// carries its `@`.
        names: Vec<String>,
    },
    /// Picked twice, or picked under two names of one identity.
    #[error("recipient {name:?} is picked more than once")]
    Repeated {
        /// The name picked again.
        name: String,
    },
    /// The writer picked themself.
    #[error("recipient {name:?} is the one writing it")]
    ToSelf {
        /// The name as given.
        name: String,
    },
}

/// The `@name`s typed in `text`, lowercased, each once, in the order typed.
///
/// Not a mention: text in a code span or a fenced block, an `@` inside a word
/// or an address (`a@b.c`, `https://x/@y`), or one followed by `/` (a package
/// scope such as `@types/node`). A name's trailing `.`, `-` or `_` is the
/// sentence around it, not the name.
#[must_use]
pub fn typed_mentions(text: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut fenced = false;
    for line in text.lines() {
        if line.trim_start().starts_with("```") {
            fenced = !fenced;
            continue;
        }
        if fenced {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        let mut in_code = false;
        let mut i = 0;
        while i < chars.len() {
            let c = chars[i];
            if c == '`' {
                in_code = !in_code;
                i += 1;
                continue;
            }
            let after_word = i > 0 && {
                let before = chars[i - 1];
                before.is_alphanumeric() || matches!(before, '_' | '.' | '-' | '@' | '/' | ':')
            };
            if in_code || c != '@' || after_word {
                i += 1;
                continue;
            }
            let start = i + 1;
            let mut end = start;
            while end < chars.len() && continues_name(chars[end]) {
                end += 1;
            }
            i = end;
            if chars.get(end) == Some(&'/') {
                continue;
            }
            let name: String = chars[start..end]
                .iter()
                .collect::<String>()
                .trim_end_matches(['.', '-', '_'])
                .to_ascii_lowercase();
            if !name.is_empty() && !found.contains(&name) {
                found.push(name);
            }
        }
    }
    found
}

/// Whether `c` is part of the `@name` it follows. Every character outside
/// ASCII counts, accents, joiners and invisible ones included, so a name that
/// leaves the board's set is read whole and refused as nobody's, never cut
/// back to a shorter name someone has (DL-597 item 2). ASCII spaces and
/// punctuation other than `-`, `_` and `.` end it, as any whitespace does.
fn continues_name(c: char) -> bool {
    if c.is_ascii() {
        c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.')
    } else {
        !c.is_whitespace()
    }
}

/// The current names a write by `writer` goes to: each of `picked`, then
/// each `@name` typed in `text`, every one as the name it currently means.
/// A typed `@name` of the writer, or of someone already picked, adds no one.
///
/// Known means a bound session ([`BoardNames::identity`]), or one of
/// `others` (people, declared defaults, the card's writers), through its
/// aliases either way.
///
/// # Errors
/// [`AddressError::Repeated`] or [`AddressError::ToSelf`] for the first such
/// pick; else [`AddressError::Unknown`] naming every unknown name, picked
/// names first.
pub fn address(
    names: &BoardNames,
    others: &[String],
    writer: &str,
    picked: &[String],
    text: &str,
) -> Result<Vec<String>, AddressError> {
    let me = names.current(writer);
    let known = |current: &str| {
        names.identity(current).is_some() || others.iter().any(|o| names.current(o) == current)
    };
    let mut to: Vec<String> = Vec::new();
    let mut unknown: Vec<String> = Vec::new();
    for (i, name) in picked.iter().enumerate() {
        let current = names.current(name);
        if picked[..i].contains(name) || to.iter().any(|t| t == current) {
            return Err(AddressError::Repeated { name: name.clone() });
        }
        if current == me {
            return Err(AddressError::ToSelf { name: name.clone() });
        }
        if known(current) {
            to.push(current.to_owned());
        } else {
            unknown.push(name.clone());
        }
    }
    for name in typed_mentions(text) {
        let current = names.current(&name);
        if current == me || to.iter().any(|t| t == current) {
            continue;
        }
        if known(current) {
            to.push(current.to_owned());
        } else {
            unknown.push(format!("@{name}"));
        }
    }
    if unknown.is_empty() {
        Ok(to)
    } else {
        Err(AddressError::Unknown { names: unknown })
    }
}

#[cfg(test)]
mod tests {
    use hylla_settings::{BoardAliases, BoardIdentity};

    use super::*;

    fn names() -> BoardNames {
        BoardNames::new(
            BoardAliases {
                aliases: [("orchestrator", "orch"), ("hylla-main", "orch")]
                    .into_iter()
                    .map(|(a, b)| (a.to_owned(), b.to_owned()))
                    .collect(),
            },
            ["orch", "planner"]
                .into_iter()
                .map(|n| BoardIdentity {
                    name: n.to_owned(),
                    uuid: format!("u-{n}"),
                    bound_at: "2026-10-11T00:00:00Z".to_owned(),
                    last_seen: "2026-10-11T00:00:00Z".to_owned(),
                })
                .collect(),
        )
    }

    fn list(names: &[&str]) -> Vec<String> {
        names.iter().map(|s| (*s).to_owned()).collect()
    }

    #[test]
    fn mentions_are_found_where_a_person_types_them_and_nowhere_else() {
        let text = "@planner please, and @Orch.\n\
                    mail me@example.com or see https://x.io/@valv\n\
                    `@code` and @types/node stay out, (@hylla-main) is in\n\
                    ```\n@fenced\n```\n\
                    @planner again, @ alone, @valv_";
        assert_eq!(
            typed_mentions(text),
            ["planner", "orch", "hylla-main", "valv"]
        );
    }

    /// A name running on past the board's character set is the whole name,
    /// never its first part: `@valvé` must not reach `valv` (DL-619 item 1).
    #[test]
    fn a_mention_is_never_cut_short_at_a_character_outside_the_set() {
        let n = BoardNames::new(
            BoardAliases::default(),
            ["valv"]
                .into_iter()
                .map(|n| BoardIdentity {
                    name: n.to_owned(),
                    uuid: format!("u-{n}"),
                    bound_at: "2026-10-11T00:00:00Z".to_owned(),
                    last_seen: "2026-10-11T00:00:00Z".to_owned(),
                })
                .collect(),
        );
        for text in [
            "@valvé ping",
            "@valve\u{301} ping",
            "@valv\u{301} ping",
            "@valv\u{200d}x ping",
            "@valv\u{200b} ping",
            "@valvЁ ping",
        ] {
            let found = typed_mentions(text);
            assert_ne!(found, ["valv"], "{text:?} was cut short");
            assert!(
                matches!(
                    address(&n, &[], "developer", &[], text),
                    Err(AddressError::Unknown { .. })
                ),
                "{text:?} must be refused"
            );
        }
        assert_eq!(typed_mentions("@valv, ping"), ["valv"]);
        assert_eq!(typed_mentions("(@valv) ping"), ["valv"]);
    }

    #[test]
    fn picks_and_mentions_become_current_names_each_once() {
        let n = names();
        let to = address(
            &n,
            &list(&["developer"]),
            "developer",
            &list(&["orchestrator"]),
            "cc @planner and @orch, @developer",
        )
        .expect("addressed");
        assert_eq!(to, ["orch", "planner"]);
    }

    #[test]
    fn a_name_nobody_has_is_refused_picked_or_typed() {
        let n = names();
        assert_eq!(
            address(&n, &[], "developer", &list(&["valv"]), ""),
            Err(AddressError::Unknown {
                names: list(&["valv"])
            })
        );
        assert_eq!(
            address(&n, &[], "developer", &list(&["planner"]), "ask @valv"),
            Err(AddressError::Unknown {
                names: list(&["@valv"])
            })
        );
        assert_eq!(
            address(
                &n,
                &[],
                "developer",
                &list(&["ghost", "planner"]),
                "ask @media, @planner and @valvé"
            ),
            Err(AddressError::Unknown {
                names: list(&["ghost", "@media", "@valvé"])
            }),
            "every unknown name is named, not only the first"
        );
        assert_eq!(
            address(&n, &list(&["valv"]), "developer", &[], "ask @valv"),
            Ok(list(&["valv"])),
            "a name the caller knows, such as a writer on the card, is known"
        );
    }

    #[test]
    fn two_names_of_one_identity_or_the_writer_are_refused_as_picks() {
        let n = names();
        assert_eq!(
            address(&n, &[], "developer", &list(&["orch", "orchestrator"]), ""),
            Err(AddressError::Repeated {
                name: "orchestrator".to_owned()
            })
        );
        assert_eq!(
            address(&n, &[], "orch", &list(&["hylla-main"]), ""),
            Err(AddressError::ToSelf {
                name: "hylla-main".to_owned()
            })
        );
    }
}
