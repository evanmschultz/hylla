//! The break points an artifact TYPE declares (DL-395 item 3): which of
//! Hylla's own splitting rules cuts content over the size, and the size.
//!
//! The rules themselves are graph construction, so they are Hylla's and fixed
//! (DL-402); which one a type uses, and at what size, is the type's
//! declaration. A name this build does not know is refused wherever it is
//! read, never mapped to a rule it might have meant.

use std::fmt;
use std::num::NonZeroUsize;

use serde::{Deserialize, Serialize};
use thiserror::Error;

/// One of Hylla's own splitting rules.
///
/// Every rule cuts only between grapheme clusters, never grows a piece past the
/// size, and partitions the text: the pieces concatenate to the input byte for
/// byte, so nothing is stored twice (zero overlap, DL-386 item 3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Splitter {
    /// The last line break inside the window, then the last whitespace.
    Lines,
    /// The last blank line, then line break, then whitespace: the plain-text
    /// route's rule (DL-386 item 1).
    Paragraphs,
}

impl Splitter {
    /// Every rule, in name order.
    pub const ALL: [Self; 2] = [Self::Lines, Self::Paragraphs];

    /// The name a declaration spells.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            Self::Lines => "lines",
            Self::Paragraphs => "paragraphs",
        }
    }

    /// The rule named `name`, exactly.
    ///
    /// # Errors
    /// [`UnknownSplitter`] naming every rule this build has.
    pub fn parse(name: &str) -> Result<Self, UnknownSplitter> {
        Self::ALL
            .into_iter()
            .find(|s| s.name() == name)
            .ok_or_else(|| UnknownSplitter {
                name: name.to_owned(),
            })
    }
}

impl fmt::Display for Splitter {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// A splitter name this build has no rule for.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error(
    "{name:?} is not a splitter. Splitters: {}.",
    Splitter::ALL.map(Splitter::name).join(", ")
)]
pub struct UnknownSplitter {
    /// The name as declared.
    pub name: String,
}

/// What an artifact type declares about breaking its content: the rule and
/// the size in characters.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeSplit {
    /// The rule that cuts content over the size.
    pub splitter: Splitter,
    /// The size, in characters (Unicode scalar values).
    pub max_chars: NonZeroUsize,
}

impl fmt::Display for TypeSplit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} at {} chars", self.splitter, self.max_chars)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_rule_round_trips_through_its_name() {
        for splitter in Splitter::ALL {
            assert_eq!(Splitter::parse(splitter.name()), Ok(splitter));
            let json = serde_json::to_value(splitter).expect("serializes");
            assert_eq!(json, serde_json::json!(splitter.name()));
        }
    }

    #[test]
    fn an_unknown_name_is_refused_naming_every_rule() {
        for name in ["", "Lines", "sentences", " lines"] {
            let err = Splitter::parse(name).expect_err(name);
            let text = err.to_string();
            assert!(
                text.contains("lines") && text.contains("paragraphs"),
                "{text}"
            );
        }
    }
}
