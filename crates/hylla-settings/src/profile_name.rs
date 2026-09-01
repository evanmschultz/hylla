//! The canonical prompt-profile key.
//!
//! A profile is a user-named set of prompt templates chosen at ingest
//! (`math-books`, `chem-epub`, …) with no fixed vocabulary. Every surface that
//! stores, binds or reads a profile keys on [`ProfileName`], and
//! [`ProfileName::parse`] is its ONLY constructor, so one user-visible name has
//! exactly one stored key no matter which surface minted it.
//!
//! Identity rule: NFC, then EXACT comparison.
//! - NFC because APFS stores names decomposed, so the same typed name reaches
//!   two surfaces in two encodings and would otherwise mint two rows.
//! - EXACT, with NO case folding, because folding mutates letters and is not
//!   one-to-one: `ß` folds to `ss`, so `straße` and `strasse` — two names a user
//!   can deliberately declare — would silently merge into ONE primary-key row
//!   and one set of prompt bodies, unrecoverably and with nothing left to
//!   explain it. Exact comparison fails the other way: a case typo mints a
//!   visibly empty second profile, immediately obvious and fixed by retyping.
//!   One failure is silent and data-merging, the other loud and reversible.
//!
//! Case folding IS correct in [`crate::trust`] and does not transfer here: a
//! path is compared against something the OS also compares case-insensitively,
//! and there folding runs only in the DENIAL direction where over-denial is
//! safe. A profile name is a label with no external authority and no safe
//! direction.

use thiserror::Error;
use unicode_normalization::UnicodeNormalization;

/// The reserved default profile's spelling. Private: the only way to name the
/// default is [`DEFAULT_PROFILE`], so no surface can restate the literal and
/// drift from it.
const DEFAULT_PROFILE_LITERAL: &str = "default";

/// Why a string cannot be a profile key.
#[derive(Debug, Error, PartialEq, Eq, Clone)]
pub enum ProfileNameError {
    /// The name was empty or nothing but whitespace. Both CLI and SQLite accept
    /// such a string today, and it would bind an invisible profile that
    /// fail-louds at every enrichment — a declaration Hylla cannot enforce.
    /// Carries the offending input so the caller can echo what was typed.
    #[error("profile name {input:?} is empty or whitespace-only")]
    Blank {
        /// The rejected input, exactly as supplied.
        input: String,
    },
}

/// A validated, NFC-normalized profile key.
///
/// Constructible ONLY through [`ProfileName::parse`], so the normalization
/// cannot be bypassed by a surface holding a raw `String`. Equality, ordering
/// and hashing are byte-exact over the normalized form, which is also what
/// reaches storage as the primary key.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ProfileName(String);

impl ProfileName {
    /// Normalizes `raw` into a profile key: NFC, then surrounding whitespace
    /// removed.
    ///
    /// Whitespace is stripped because a trailing space is invisible in every
    /// surface that displays the name, so keeping it would mint a second
    /// profile indistinguishable from the first.
    ///
    /// # Errors
    /// [`ProfileNameError::Blank`] when nothing remains.
    pub fn parse(raw: &str) -> Result<Self, ProfileNameError> {
        let normalized: String = raw.nfc().collect();
        let trimmed = normalized.trim();
        if trimmed.is_empty() {
            return Err(ProfileNameError::Blank {
                input: raw.to_owned(),
            });
        }
        Ok(Self(trimmed.to_owned()))
    }

    /// The stored key.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for ProfileName {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// The reserved profile an unset binding resolves to.
///
/// Minted through [`ProfileName::parse`] like any user profile — a reserved
/// name built by wrapping a literal directly would be the one key in the system
/// that skipped normalization, and every surface spelling it independently is
/// exactly the divergence this type exists to prevent. Lazy rather than `const`
/// because the constructor is fallible; the literal is compile-time fixed, so a
/// panic here would be a build-time defect, not a runtime input error.
pub static DEFAULT_PROFILE: std::sync::LazyLock<ProfileName> = std::sync::LazyLock::new(|| {
    ProfileName::parse(DEFAULT_PROFILE_LITERAL).expect("reserved default profile name is valid")
});

#[cfg(test)]
mod tests {
    use super::{DEFAULT_PROFILE, ProfileName, ProfileNameError};

    /// Composition identity: `é` typed composed (U+00E9) and decomposed
    /// (`e` + U+0301) are ONE profile, because APFS hands the second spelling to
    /// any surface reading a directory name. Control on the same constructor: a
    /// name differing in an actual letter stays a different profile, so a
    /// constructor collapsing everything to one key fails here.
    #[test]
    fn nfc_composition_variants_are_one_key_and_distinct_letters_are_not() {
        let composed = ProfileName::parse("caf\u{e9}-notes").expect("composed");
        let decomposed = ProfileName::parse("cafe\u{301}-notes").expect("decomposed");
        assert_eq!(composed, decomposed);
        assert_eq!(composed.as_str(), decomposed.as_str());

        let other_letter = ProfileName::parse("caf\u{e8}-notes").expect("grave");
        assert_ne!(composed, other_letter);
    }

    /// Empty and whitespace-only names are refused, and the refusal carries the
    /// exact input so the caller can show what was typed.
    #[test]
    fn blank_names_are_refused_with_the_offending_input() {
        for raw in ["", "   ", "\t\n", "\u{a0}"] {
            let err = ProfileName::parse(raw).expect_err("blank must be refused");
            assert_eq!(
                err,
                ProfileNameError::Blank {
                    input: raw.to_owned()
                }
            );
        }
    }

    /// The reserved default is a `ProfileName` produced by the same constructor
    /// every user profile goes through, so no surface can mint a divergent
    /// spelling of it.
    #[test]
    fn default_profile_is_minted_by_the_shared_constructor() {
        let reparsed = ProfileName::parse(DEFAULT_PROFILE.as_str()).expect("default reparses");
        assert_eq!(*DEFAULT_PROFILE, reparsed);
        assert_eq!(DEFAULT_PROFILE.as_str(), "default");
    }

    /// Case is significant: `Math-Books` and `math-books` are two profiles, so
    /// neither can read the other's stored bodies.
    #[test]
    fn ascii_case_variants_are_distinct_profiles() {
        let upper = ProfileName::parse("Math-Books").expect("upper");
        let lower = ProfileName::parse("math-books").expect("lower");
        assert_ne!(upper, lower);
        assert_ne!(upper.as_str(), lower.as_str());
    }

    /// The pair the exact-comparison rule turns on: full Unicode case folding
    /// maps `ß` to `ss`, which would merge two deliberately-declared profiles
    /// into one primary-key row. They stay two keys.
    #[test]
    fn strasse_sharp_s_and_double_s_are_distinct_profiles() {
        let sharp = ProfileName::parse("stra\u{df}e").expect("sharp s");
        let double = ProfileName::parse("strasse").expect("double s");
        assert_ne!(sharp, double);
        assert_ne!(sharp.as_str(), double.as_str());
    }

    /// Surrounding whitespace is not a second profile.
    #[test]
    fn surrounding_whitespace_normalizes_away() {
        assert_eq!(
            ProfileName::parse("  papers  ").expect("padded"),
            ProfileName::parse("papers").expect("bare")
        );
    }
}
