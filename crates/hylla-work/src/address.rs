//! Who a board write reaches: the names picked for it, each turned into the
//! one current name it means (DL-438 item 5). Nothing is read out of the
//! text (DL-681 item 2): an `@` the writer typed is plain text, so an email
//! address or an unpicked name never adds a recipient or refuses a write.
//!
//! A picked name nobody on the board has is refused, never sent silently
//! (DL-534 item 7); the caller keeps the writer's text.

use hylla_settings::BoardNames;

/// Why the names a write is addressed to were refused.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum AddressError {
    /// No session or person on the board has these names: every one, so the
    /// writer fixes them all at once.
    #[error("no session or person on this board is called {}", names.join(", "))]
    Unknown {
        /// Each name as given, in the order picked.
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

/// The current names a write by `writer` goes to: each of `picked`, as the
/// name it currently means.
///
/// Known means a bound session ([`BoardNames::identity`]), or one of
/// `others` (people, declared defaults, the card's writers), through its
/// aliases either way.
///
/// # Errors
/// [`AddressError::Repeated`] or [`AddressError::ToSelf`] for the first such
/// pick; else [`AddressError::Unknown`] naming every unknown name.
pub fn address(
    names: &BoardNames,
    others: &[String],
    writer: &str,
    picked: &[String],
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
    fn picks_become_current_names_each_once() {
        let n = names();
        let to = address(
            &n,
            &list(&["developer"]),
            "developer",
            &list(&["orchestrator", "planner"]),
        )
        .expect("addressed");
        assert_eq!(to, ["orch", "planner"]);
    }

    #[test]
    fn a_picked_name_nobody_has_is_refused() {
        let n = names();
        assert_eq!(
            address(&n, &[], "developer", &list(&["valv"])),
            Err(AddressError::Unknown {
                names: list(&["valv"])
            })
        );
        assert_eq!(
            address(&n, &[], "developer", &list(&["ghost", "planner", "valvé"])),
            Err(AddressError::Unknown {
                names: list(&["ghost", "valvé"])
            }),
            "every unknown name is named, not only the first"
        );
        assert_eq!(
            address(&n, &list(&["valv"]), "developer", &list(&["valv"])),
            Ok(list(&["valv"])),
            "a name the caller knows, such as a writer on the card, is known"
        );
    }

    #[test]
    fn two_names_of_one_identity_or_the_writer_are_refused_as_picks() {
        let n = names();
        assert_eq!(
            address(&n, &[], "developer", &list(&["orch", "orchestrator"])),
            Err(AddressError::Repeated {
                name: "orchestrator".to_owned()
            })
        );
        assert_eq!(
            address(&n, &[], "orch", &list(&["hylla-main"])),
            Err(AddressError::ToSelf {
                name: "hylla-main".to_owned()
            })
        );
    }
}
