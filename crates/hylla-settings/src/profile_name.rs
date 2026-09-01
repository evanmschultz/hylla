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
use unicode_normalization::char::is_combining_mark;

/// The reserved default profile's spelling. Private: the only way to name the
/// default is [`DEFAULT_PROFILE`], so no surface can restate the literal and
/// drift from it.
const DEFAULT_PROFILE_LITERAL: &str = "default";

/// Why a string cannot be a profile key.
#[derive(Debug, Error, PartialEq, Eq, Clone)]
pub enum ProfileNameError {
    /// The name carried no visible character — empty, whitespace, zero-width
    /// formatting, other format controls, control characters, base-less
    /// combining marks, or any mix of
    /// those. Both CLI and SQLite accept such a string today, and it would bind
    /// an invisible profile that fail-louds at every enrichment — a declaration
    /// Hylla cannot enforce. Carries the offending input so the caller can echo
    /// what was typed.
    #[error("profile name {input:?} carries no visible character")]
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

/// Unicode's `Default_Ignorable_Code_Point` derived property, transcribed in
/// full.
///
/// Verified by expanding these ranges to a scalar set and comparing it against
/// the same property expanded from independently fetched `DerivedCoreProperties.txt`
/// at UCD 16.0 AND 17.0: equal at both — 4174 code points, zero missing, zero
/// extra, no range wrongly bounded — and the 17 ranges here coalesce 27 adjacent
/// UCD records without changing membership.
///
/// That is a transcription check against those two revisions and NOTHING more:
/// a later revision may add ranges, and the version pin in
/// `ignorable_table_is_pinned_to_the_reviewed_unicode_version` is the only thing
/// that detects the drift.
///
/// Hand-written because no crate this one already depends on exposes the
/// property, and the whole range set is transcribed rather than the code points
/// that motivated the rule: a subset is a sample, and an untranscribed
/// invisible code point mints exactly the blank-looking key the refusal exists
/// to stop.
const DEFAULT_IGNORABLE: &[(char, char)] = &[
    ('\u{ad}', '\u{ad}'),
    ('\u{34f}', '\u{34f}'),
    ('\u{61c}', '\u{61c}'),
    ('\u{115f}', '\u{1160}'),
    ('\u{17b4}', '\u{17b5}'),
    ('\u{180b}', '\u{180f}'),
    ('\u{200b}', '\u{200f}'),
    ('\u{202a}', '\u{202e}'),
    ('\u{2060}', '\u{206f}'),
    ('\u{3164}', '\u{3164}'),
    ('\u{fe00}', '\u{fe0f}'),
    ('\u{feff}', '\u{feff}'),
    ('\u{ffa0}', '\u{ffa0}'),
    ('\u{fff0}', '\u{fff8}'),
    ('\u{1bca0}', '\u{1bca3}'),
    ('\u{1d173}', '\u{1d17a}'),
    ('\u{e0000}', '\u{e0fff}'),
];

/// `General_Category=Cf` MINUS `Default_Ignorable_Code_Point`, transcribed in
/// full — the format characters [`DEFAULT_IGNORABLE`] does NOT reach.
///
/// Derived by expanding `Cf` from `UnicodeData.txt` and subtracting
/// `Default_Ignorable_Code_Point` from `DerivedCoreProperties.txt`, at UCD 16.0
/// AND 17.0: the same 32 code points at both, coalescing here into 9 ranges. The
/// difference was cross-checked against `regex-syntax` 0.8.11's independently
/// generated `FORMAT` and `DEFAULT_IGNORABLE_CODE_POINT` tables (Unicode 16.0.0),
/// which agree scalar-for-scalar.
///
/// That is a transcription check against those two revisions and NOTHING more;
/// the pin in `transcribed_tables_are_pinned_to_the_reviewed_unicode_version` is
/// the only thing that detects a later revision adding members.
///
/// A NAMED class boundary rather than the code points that motivated the rule,
/// for the reason [`DEFAULT_IGNORABLE`] is transcribed whole: a subset is a
/// sample, and an untranscribed member mints exactly the blank-looking key the
/// refusal exists to stop.
///
/// Unicode recommends a VISIBLE FALLBACK GLYPH for some of these — the
/// interlinear annotation controls, the Egyptian hieroglyph format controls. That
/// recommendation is about RENDERING, so it varies by renderer and cannot be
/// relied on for a value that becomes a text primary key, where the question is
/// whether a user can see, reproduce and recognise the name they declared.
/// U+0600 shows the structural case: a prepended concatenation mark combines with
/// FOLLOWING digits, so alone it has nothing to combine with — the argument that
/// already refuses a base-less combining mark.
const NON_IGNORABLE_FORMAT: &[(char, char)] = &[
    ('\u{600}', '\u{605}'),
    ('\u{6dd}', '\u{6dd}'),
    ('\u{70f}', '\u{70f}'),
    ('\u{890}', '\u{891}'),
    ('\u{8e2}', '\u{8e2}'),
    ('\u{fff9}', '\u{fffb}'),
    ('\u{110bd}', '\u{110bd}'),
    ('\u{110cd}', '\u{110cd}'),
    ('\u{13430}', '\u{1343f}'),
];

/// Whether `c` is outside all five invisibility classes this recogniser knows:
/// `White_Space`, the transcribed [`DEFAULT_IGNORABLE`] property, the transcribed
/// [`NON_IGNORABLE_FORMAT`] remainder of `General_Category=Cf`, the `Cc` control
/// category, and `General_Category=Mark`.
///
/// The mark class is exactly what `unicode_normalization::char::is_combining_mark`
/// answers, so it is `Mn` ∪ `Mc` ∪ `Me` and this recogniser DOES NOT separate
/// them. A spacing `Mc` mark — a Devanagari matra — does occupy width, so
/// calling it non-visible is deliberately over-broad, and its one consequence is
/// that a name of NOTHING BUT matras is refused. Nothing available here can draw
/// the finer line: `canonical_combining_class` is 0 for `Mc`, 0 for `Me` U+20DD,
/// and 0 for many `Mn` too — nonzero for only SOME, U+0301 being 230 and U+0323
/// being 220 — so a zero class excludes no category and a nonzero one selects no
/// category, and it cannot stand in for the category test.
///
/// A BOUNDED recogniser, not a judgement about rendering, and those five classes
/// are ALL it covers. Still reading as visible: unassigned and private-use
/// scalars, which no font draws; anything invisible only in the font at hand; and
/// any class a Unicode revision newer than the tables introduces. It also says
/// nothing about clusters: a mark's WIDTH depends on the base it attaches to, and
/// this looks at one scalar at a time.
///
/// The rule is about visible CONTENT, never about forbidden characters: ZWNJ
/// and ZWJ carry meaning inside Indic words and compose emoji sequences, a
/// control character can sit inside an otherwise-visible name, and marks are how
/// most of the world's scripts spell — a name holding ANY visible base keeps
/// every mark it was typed with. Only a name made ENTIRELY of such characters is
/// unenforceable.
fn is_visible(c: char) -> bool {
    !c.is_whitespace()
        && !c.is_control()
        && !is_combining_mark(c)
        && !DEFAULT_IGNORABLE
            .iter()
            .any(|&(low, high)| c >= low && c <= high)
        && !NON_IGNORABLE_FORMAT
            .iter()
            .any(|&(low, high)| c >= low && c <= high)
}

impl ProfileName {
    /// Normalizes `raw` into a profile key: NFC, then surrounding whitespace
    /// removed.
    ///
    /// Whitespace is stripped because a trailing space is invisible in every
    /// surface that displays the name, so keeping it would mint a second
    /// profile indistinguishable from the first.
    ///
    /// # Errors
    /// [`ProfileNameError::Blank`] when no character is visible. `trim` alone
    /// cannot decide this: it keys on `White_Space`, which the format
    /// characters, the control characters and the combining marks are not, so
    /// they survive it and would key a profile nothing renders.
    pub fn parse(raw: &str) -> Result<Self, ProfileNameError> {
        let normalized: String = raw.nfc().collect();
        let trimmed = normalized.trim();
        if !trimmed.chars().any(is_visible) {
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

    /// A name every one of whose characters renders nothing is refused on the
    /// same terms as an empty one: it would bind a key indistinguishable from
    /// blank in every surface that displays it. `trim` cannot see these — they
    /// are format characters, not `White_Space`.
    #[test]
    fn names_with_no_visible_character_are_refused() {
        for raw in ["\u{200b}", "\u{feff}", "\u{2060}", "\u{200b} \u{200b}"] {
            let err = ProfileName::parse(raw).expect_err("invisible must be refused");
            assert_eq!(
                err,
                ProfileNameError::Blank {
                    input: raw.to_owned()
                }
            );
        }
    }

    /// Control characters render nothing and are pasteable, so a name made only
    /// of them binds the same invisible key an all-zero-width name would. Neither
    /// `White_Space` nor `Default_Ignorable_Code_Point` covers the Cc category,
    /// so this arm is the only thing refusing them.
    #[test]
    fn names_of_only_control_characters_are_refused() {
        for raw in ["\u{1}", "\u{7f}", "\u{85}", "\u{2} "] {
            let err = ProfileName::parse(raw).expect_err("control-only must be refused");
            assert_eq!(
                err,
                ProfileNameError::Blank {
                    input: raw.to_owned()
                }
            );
        }
    }

    /// A combining mark has no base to sit on when it is the whole name, so it
    /// renders as nothing and keys a zero-width profile — the same unenforceable
    /// declaration an all-zero-width or all-control name would bind. None of the
    /// other three classes reaches it: a mark is not `White_Space`, not `Cc`, and
    /// not `Default_Ignorable_Code_Point`. `Mn` and `Me` are covered here because
    /// they are what a base-less mark realistically is.
    #[test]
    fn names_of_only_combining_marks_are_refused() {
        for raw in ["\u{301}", "\u{323}", "\u{20dd}", "\u{301}\u{323}"] {
            let err = ProfileName::parse(raw).expect_err("mark-only must be refused");
            assert_eq!(
                err,
                ProfileNameError::Blank {
                    input: raw.to_owned()
                }
            );
        }
    }

    /// Format characters OUTSIDE `Default_Ignorable_Code_Point` render nothing
    /// on their own and are pasteable, so a name made only of them binds the
    /// same invisible key an all-zero-width name would. None of the other four
    /// classes reaches them: they are not `White_Space`, not `Cc`, not marks,
    /// and by construction not default-ignorable. Unicode recommends a fallback
    /// glyph for some — that is a rendering recommendation a renderer may
    /// decline, not a property of the character, and a text primary key cannot
    /// rest on it.
    #[test]
    fn names_of_only_non_ignorable_format_characters_are_refused() {
        for raw in ["\u{600}", "\u{fff9}", "\u{13430}", "\u{600} "] {
            let err = ProfileName::parse(raw).expect_err("format-only must be refused");
            assert_eq!(
                err,
                ProfileNameError::Blank {
                    input: raw.to_owned()
                }
            );
        }
    }

    /// The refusal is about a name with no visible content, never about format
    /// characters themselves. U+0600 is a PREPENDED CONCATENATION MARK whose
    /// documented use is to combine with the digits that FOLLOW it, and an
    /// interlinear annotation carries real text between its controls — both are
    /// declarations Hylla enforces rather than vetoes, and each stores
    /// byte-identical to what was typed. A fix that refused any name CONTAINING
    /// a format character would refuse both.
    #[test]
    fn a_visible_character_keeps_interior_format_characters_valid() {
        for raw in [
            "\u{600}123",
            "\u{600}\u{661}\u{662}",
            "\u{fff9}kanji\u{fffa}yomi\u{fffb}",
        ] {
            let name = ProfileName::parse(raw).expect("visible content is accepted");
            assert_eq!(name.as_str(), raw);
        }
    }

    /// The refusal is about a name with NO base, never about marks themselves —
    /// most of the world's scripts spell with them. A Latin base carrying a
    /// combining acute that NFC has no precomposed form for, and a Devanagari
    /// syllable whose matra is a SPACING `Mc` mark, both construct and store
    /// byte-identical to what was typed. A fix that refused any name containing a
    /// mark would refuse both.
    #[test]
    fn a_base_character_keeps_its_combining_marks() {
        for raw in ["q\u{301}", "\u{915}\u{93e}", "\u{915}\u{94b}\u{903}"] {
            let name = ProfileName::parse(raw).expect("a base keeps its marks");
            assert_eq!(name.as_str(), raw);
        }
    }

    /// Zero-width characters are not forbidden, only insufficient. A Devanagari
    /// name whose ZWNJ blocks a ligature, a ZWJ-composed emoji, and a name
    /// carrying an interior control character are real declarations Hylla
    /// enforces rather than vetoes — each constructs and reaches storage
    /// byte-identical to what was typed. Refusing any of them would make this a
    /// forbidden-character list instead of a visible-content rule.
    #[test]
    fn a_visible_character_keeps_interior_zero_width_names_valid() {
        for raw in [
            "\u{915}\u{94d}\u{200c}\u{937}",
            "\u{1f469}\u{200d}\u{1f4bb}",
            "papers\u{1}notes",
        ] {
            let name = ProfileName::parse(raw).expect("visible content is accepted");
            assert_eq!(name.as_str(), raw);
        }
    }

    /// The normalisation dependency's UCD as of the last review of BOTH
    /// transcribed tables — [`super::DEFAULT_IGNORABLE`] and
    /// [`super::NON_IGNORABLE_FORMAT`] — whose docstrings each record the
    /// scalar-set check they passed at this revision.
    const PINNED_UCD: (u8, u8, u8) = (17, 0, 0);

    /// Both transcribed tables are snapshots, and a UCD revision that ADDS a
    /// member to EITHER leaves it silently permissive — minting the
    /// blank-looking key the refusal exists to stop. Pinning the normalisation
    /// dependency's own UCD turns that into a build failure at the one event
    /// that can invalidate them. It does NOT detect a UCD release Hylla has not
    /// yet pulled: nothing in the build can see a Unicode version no dependency
    /// carries.
    #[test]
    fn transcribed_tables_are_pinned_to_the_reviewed_unicode_version() {
        assert_eq!(
            unicode_normalization::UNICODE_VERSION,
            PINNED_UCD,
            "normalisation dependency moved to a new UCD: re-transcribe BOTH \
             tables against it — the Default_Ignorable_Code_Point ranges in \
             DEFAULT_IGNORABLE and the General_Category=Cf minus \
             Default_Ignorable_Code_Point ranges in NON_IGNORABLE_FORMAT — \
             re-verify each against an independent source, then update \
             PINNED_UCD and both provenance docstrings"
        );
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
