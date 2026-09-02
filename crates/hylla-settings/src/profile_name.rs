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
    /// EVERY scalar fell in a class [`ProfileName::parse`] enumerates — empty,
    /// whitespace, zero-width formatting, other format controls, control
    /// characters, base-less combining marks, base-less conjoining Hangul
    /// medials and finals not spelling an incomplete syllable, or any mix of
    /// those. Both CLI and SQLite accept such
    /// a string today, and it would bind a profile that fail-louds at every
    /// enrichment — a declaration Hylla cannot enforce. Carries the offending
    /// input so the caller can echo what was typed.
    #[error("profile name {input:?} is made entirely of characters Hylla refuses as invisible")]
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
/// `transcribed_tables_are_pinned_to_the_reviewed_unicode_version` is the only
/// thing that detects the drift.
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

/// Conjoining Hangul jungseong and jongseong, transcribed in full.
///
/// Derived by taking every scalar whose Unicode name carries `JUNGSEONG` or
/// `JONGSEONG` from `UnicodeData.txt` at UCD 17.0, cross-checked against Python
/// `unicodedata` at 16.0: the same 232 scalars at both, coalescing into the
/// three ranges here, none of them outside the Hangul Jamo and Hangul Jamo
/// Extended-B blocks, and none in the Hangul Compatibility Jamo block whose
/// letters stand alone.
///
/// A jungseong is a syllable MEDIAL and a jongseong a syllable FINAL: each
/// attaches to a PRECEDING syllable-initial, so one standing as a whole name has
/// nothing to combine with — the argument that already refuses a base-less
/// combining mark and a lone `U+0600`. Choseong are deliberately NOT here: a
/// syllable-initial OPENS a cluster instead of attaching to one, and refusing it
/// would refuse a name that begins a Hangul cluster.
///
/// A `General_Category` test cannot stand in for this table. All 232 are `Lo` —
/// they are LETTERS — so any rule that admits a letter admits every one of them.
///
/// Starts at `U+1160`, the jungseong FILLER, not at `U+1161`: the filler is
/// itself a jungseong and the property is what defines this set. It is also
/// default-ignorable, so this table and [`DEFAULT_IGNORABLE`] overlap by one
/// scalar — deliberately, because a boundary at `U+1161` would rest on the OTHER
/// table's membership rather than on the property, and would open silently if
/// that table ever moved.
const CONJOINING_JAMO: &[(char, char)] = &[
    ('\u{1160}', '\u{11ff}'),
    ('\u{d7b0}', '\u{d7c6}'),
    ('\u{d7cb}', '\u{d7fb}'),
];

/// The Hangul syllable position a scalar may occupy — the encoding structure a
/// syllable is spelled in, decidable from the scalar alone.
#[derive(Clone, Copy, PartialEq, Eq)]
enum JamoPosition {
    /// Syllable-initial, `U+115F` included: the filler IS a leading element.
    Leading,
    /// Syllable-medial, `U+1160` included on the same reasoning.
    Medial,
    /// Syllable-final. Has no filler — a syllable with no final simply omits it.
    Trailing,
}

/// Stands in for a MISSING syllable-initial.
const CHOSEONG_FILLER: char = '\u{115f}';

/// Stands in for a MISSING syllable-medial.
const JUNGSEONG_FILLER: char = '\u{1160}';

/// Which syllable position `c` may occupy, or `None` when it is not a
/// conjoining jamo.
///
/// The three spans are the Hangul Jamo block split at its documented position
/// boundaries, plus Extended-A leading and the Extended-B medial and trailing
/// spans. `hangul_position_spans_agree_with_the_conjoining_jamo_table` locks
/// [`JamoPosition::Medial`] ∪ [`JamoPosition::Trailing`] against
/// [`CONJOINING_JAMO`] over every scalar, and
/// `hangul_position_spans_match_the_unicode_name_of_every_scalar` decides each
/// position from the scalars' Unicode names independently of both. Both are
/// GUARDS against drift, and the second states the boundary neither reaches.
///
/// Leading reaches `U+A97C` and stops: `U+A97D..U+A97F` are unassigned.
fn jamo_position(c: char) -> Option<JamoPosition> {
    match c {
        '\u{1100}'..='\u{115f}' | '\u{a960}'..='\u{a97c}' => Some(JamoPosition::Leading),
        '\u{1160}'..='\u{11a7}' | '\u{d7b0}'..='\u{d7c6}' => Some(JamoPosition::Medial),
        '\u{11a8}'..='\u{11ff}' | '\u{d7cb}'..='\u{d7fb}' => Some(JamoPosition::Trailing),
        _ => None,
    }
}

/// A syllable block opened by a leading element.
#[derive(Clone, Copy)]
struct OpenSyllable {
    /// A medial element has been seen, so the block has `L V` structure and a
    /// trailing element would belong to it.
    medial: bool,
    /// Some element of the block is a real jamo rather than a filler.
    content: bool,
}

/// Whether `s` spells an INCOMPLETE SYLLABLE — a Hangul syllable block whose
/// missing element is written with a filler and whose remaining elements are
/// real jamo.
///
/// **A CHARACTER-PROPERTY RULE, NOT A RENDERING ONE.** Syllable structure is
/// part of the ENCODING: a block is a leading element that may be a choseong or
/// [`CHOSEONG_FILLER`], a medial that may be a jungseong or
/// [`JUNGSEONG_FILLER`], and an optional trailing jongseong. That grammar is
/// decidable from the scalar sequence with no shaper and no font, and nothing
/// here measures width.
///
/// Needed because the per-scalar recogniser cannot see a combination: `U+115F`
/// is default-ignorable and a jungseong is a conjoining medial, so every scalar
/// of `U+115F U+1161` falls in a refused class while the SEQUENCE is a syllable
/// missing only its initial. A real choseong never needs this — NFC composes it
/// with a following jungseong into a precomposed syllable, which no class
/// refuses. Only the fillers, which compose with nothing, reach here.
///
/// **A BLOCK OF NOTHING BUT FILLERS IS NOT CONTENT.** A filler stands in for a
/// MISSING element, so a name spelled entirely of them declares nothing and must
/// stay refused exactly as an empty name is — hence `content`. `L V` structure
/// is likewise required, so a leading element with no medial after it is not a
/// syllable and a medial or trailing element with no leading element before it
/// still has nothing to attach to.
fn carries_incomplete_syllable(s: &str) -> bool {
    let mut block: Option<OpenSyllable> = None;
    for c in s.chars() {
        match jamo_position(c) {
            Some(JamoPosition::Leading) => {
                block = Some(OpenSyllable {
                    medial: false,
                    content: c != CHOSEONG_FILLER,
                });
            }
            Some(JamoPosition::Medial) => {
                if let Some(open) = block {
                    if open.content || c != JUNGSEONG_FILLER {
                        return true;
                    }
                    block = Some(OpenSyllable {
                        medial: true,
                        content: false,
                    });
                }
            }
            Some(JamoPosition::Trailing) => {
                if block.is_some_and(|open| open.medial) {
                    return true;
                }
                block = None;
            }
            None => block = None,
        }
    }
    false
}

/// Whether `c` is outside every class this recogniser enumerates: `White_Space`,
/// the transcribed [`DEFAULT_IGNORABLE`] property, the transcribed
/// [`NON_IGNORABLE_FORMAT`] remainder of `General_Category=Cf`, the `Cc` control
/// category, `General_Category=Mark`, and the transcribed [`CONJOINING_JAMO`]
/// medials and finals.
///
/// **It decides CLASS MEMBERSHIP, never rendered width.** Width belongs to a
/// rendered cluster under a font and a shaper; nothing about one scalar decides
/// it, so `true` here means only "in none of the enumerated classes" and must
/// never be read as "draws something".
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
/// A BOUNDED recogniser, and the enumerated classes are ALL it covers. Reading as
/// OUTSIDE them, and so able to carry a name on their own: unassigned and
/// private-use scalars, which no font draws; anything invisible only in the font
/// at hand; and any class a Unicode revision newer than the tables introduces.
/// It also says nothing about clusters — this looks at one scalar at a time. Such
/// a scalar is a RESIDUAL of a bounded contract, not a breach of it; closing one
/// means enumerating a new class here, deliberately.
///
/// The rule is about the WHOLE name, never about forbidden characters: ZWNJ and
/// ZWJ carry meaning inside Indic words and compose emoji sequences, a control
/// character can sit inside an otherwise-ordinary name, marks are how most of the
/// world's scripts spell, and a jongseong closes a Hangul syllable — a name
/// holding ANY scalar outside every class keeps every one of them. Only a name
/// made ENTIRELY of enumerated scalars is refused.
fn is_outside_refused_classes(c: char) -> bool {
    !c.is_whitespace()
        && !c.is_control()
        && !is_combining_mark(c)
        && !DEFAULT_IGNORABLE
            .iter()
            .any(|&(low, high)| c >= low && c <= high)
        && !NON_IGNORABLE_FORMAT
            .iter()
            .any(|&(low, high)| c >= low && c <= high)
        && !CONJOINING_JAMO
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
    /// WHAT THIS GUARANTEES: a name whose every scalar falls in one of the
    /// classes this module enumerates — `White_Space`, `Default_Ignorable`, the
    /// rest of `General_Category=Cf`, `Cc`, `General_Category=Mark`, conjoining
    /// Hangul medials and finals — is REFUSED with a typed error, UNLESS those
    /// scalars spell an incomplete Hangul syllable
    /// ([`carries_incomplete_syllable`]). Both halves are decided from character
    /// properties alone; neither consults a font or a shaper.
    ///
    /// WHAT IT DOES NOT: an ACCEPTED name is NOT guaranteed to render at
    /// non-zero width. Width is a property of a rendered CLUSTER under a font
    /// and a shaper, not of a scalar, so no per-scalar check can decide it —
    /// unassigned scalars, private-use scalars, and any zero-width class a newer
    /// Unicode revision introduces are all accepted here. Those are RESIDUALS of
    /// a bounded contract; each is closed, if it is worth closing, by
    /// enumerating another class.
    ///
    /// # Errors
    /// [`ProfileNameError::Blank`] when every scalar falls in an enumerated
    /// class and they spell no incomplete syllable. `trim` alone cannot decide
    /// this: it keys on `White_Space`, which
    /// the format characters, the control characters, the combining marks and
    /// the conjoining jamo are not, so they survive it.
    pub fn parse(raw: &str) -> Result<Self, ProfileNameError> {
        let normalized: String = raw.nfc().collect();
        let trimmed = normalized.trim();
        if !trimmed.chars().any(is_outside_refused_classes) && !carries_incomplete_syllable(trimmed)
        {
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

    /// A conjoining medial or final standing as a WHOLE name has no preceding
    /// syllable-initial to attach to, so it keys a profile on a fragment that
    /// cannot form a syllable — the base-less-mark argument, applied to Hangul.
    /// None of the other classes reaches these: all 232 are `General_Category=Lo`
    /// letters, not whitespace, not `Cc`, not marks, not format characters, and
    /// only `U+1160` is default-ignorable. The refusal is that character
    /// property; no rendered measurement decides it.
    #[test]
    fn names_of_only_conjoining_jamo_are_refused() {
        for raw in [
            "\u{1160}",
            "\u{1161}",
            "\u{11a8}",
            "\u{11ff}",
            "\u{1161}\u{11a8}",
            "\u{d7b0}",
            "\u{d7c6}",
            "\u{d7cb}",
            "\u{d7fb}",
            "\u{1161} ",
        ] {
            let parsed = ProfileName::parse(raw);
            assert!(
                parsed.is_err(),
                "jamo-only name {raw:?} must be refused, got {parsed:?}"
            );
            assert_eq!(
                parsed.unwrap_err(),
                ProfileNameError::Blank {
                    input: raw.to_owned()
                }
            );
        }
    }

    /// The over-refusal guard, and the reason the jamo class stops where it does:
    /// Korean names keep working. A composed syllable, a precomposed syllable
    /// carrying a further jamo, a jamo alongside other content, and a lone
    /// CHOSEONG — which opens a cluster rather than attaching to one — all
    /// construct and store byte-identical to what was typed. The bounds are
    /// pinned from both sides: `U+115E` below, `U+1200` above, `U+D7A3` below the
    /// Extended-B ranges, and `U+D7C7` in the unassigned gap BETWEEN them, so
    /// coalescing the two into one range fails here.
    #[test]
    fn hangul_syllables_and_jamo_beside_content_stay_valid() {
        for raw in [
            "\u{ac00}",
            "\u{ac00}\u{1161}",
            "papers-\u{1161}",
            "\u{1100}",
            "\u{a960}",
            "\u{115e}",
            "\u{1200}",
            "\u{d7a3}",
            "\u{d7c7}",
        ] {
            let name = ProfileName::parse(raw).expect("legitimate Hangul must be accepted");
            assert_eq!(name.as_str(), raw);
        }
    }

    /// A filler stands in for a MISSING syllable element, so a block pairing one
    /// with a real jamo is a syllable Hylla must let a user have — a refusal is
    /// the one direction a user cannot work around. The per-scalar classes
    /// cannot see it: `U+115F` is default-ignorable and a jungseong is a
    /// conjoining medial, so every scalar here is individually refusable. Each
    /// stores byte-identical to what was typed, because a filler composes with
    /// nothing.
    #[test]
    fn filler_led_incomplete_syllables_are_accepted() {
        for raw in [
            "\u{115f}\u{1161}",
            "\u{115f}\u{119e}\u{11f9}",
            "\u{1100}\u{1160}",
            "\u{115f}\u{1160}\u{11a8}",
            "\u{115f}\u{1160}\u{d7cb}",
        ] {
            let name = ProfileName::parse(raw).expect("an incomplete syllable is accepted");
            assert_eq!(name.as_str(), raw);
        }
    }

    /// The clause that stops the incomplete-syllable rule becoming a hole. A
    /// filler declares a MISSING element, so a block of nothing but fillers
    /// declares nothing and is as empty as an empty name. `L V` structure is
    /// required too: a leading element with no medial after it, and a medial or
    /// trailing element with no leading element before it, are not syllables.
    #[test]
    fn names_of_hangul_fillers_without_syllable_content_are_refused() {
        for raw in [
            "\u{115f}",
            "\u{1160}",
            "\u{115f}\u{1160}",
            "\u{1160}\u{115f}",
            "\u{115f}\u{11a8}",
            "\u{1160}\u{11a8}",
            "\u{115f}\u{1160} ",
        ] {
            let parsed = ProfileName::parse(raw);
            assert!(
                parsed.is_err(),
                "filler-only name {raw:?} must be refused, got {parsed:?}"
            );
            assert_eq!(
                parsed.unwrap_err(),
                ProfileNameError::Blank {
                    input: raw.to_owned()
                }
            );
        }
    }

    /// **GUARD.** The position split partitions exactly the table it splits, over
    /// EVERY scalar rather than a sample: a medial or trailing position and
    /// [`super::CONJOINING_JAMO`] membership are the same predicate. Without this
    /// the two transcriptions could drift apart silently, opening either a hole
    /// in the refusal or an over-refusal on the other side.
    ///
    /// It proves only that the two AGREE. It is blind to a change moving both in
    /// step, and blind to the LEADING arm entirely, since a leading jamo and an
    /// unclassified scalar are both `false` here.
    /// `hangul_position_spans_match_the_unicode_name_of_every_scalar` covers both,
    /// and states its own boundary.
    #[test]
    fn hangul_position_spans_agree_with_the_conjoining_jamo_table() {
        for scalar in 0..=0x10_FFFF_u32 {
            let Some(c) = char::from_u32(scalar) else {
                continue;
            };
            let in_table = super::CONJOINING_JAMO
                .iter()
                .any(|&(low, high)| c >= low && c <= high);
            let by_position = matches!(
                super::jamo_position(c),
                Some(super::JamoPosition::Medial | super::JamoPosition::Trailing)
            );
            assert_eq!(in_table, by_position, "disagreement at {c:?}");
        }
    }

    /// Hangul syllable position PER SCALAR, read off the Unicode NAME of each
    /// scalar in the three blocks that carry conjoining jamo: `C` for a name
    /// carrying `CHOSEONG`, `V` for `JUNGSEONG`, `T` for `JONGSEONG`, `.` for a
    /// scalar carrying none — unassigned or another script.
    ///
    /// **A SECOND, INDEPENDENT DERIVATION — that is the whole point.** An
    /// assertion that reads positions out of [`super::jamo_position`] or
    /// [`super::CONJOINING_JAMO`] can only prove those two agree with EACH OTHER,
    /// which a change moving both in step satisfies. Deriving from the NAME moves
    /// only when Unicode does.
    ///
    /// PER SCALAR, not per range: a range encoding would let a boundary shift by
    /// one scalar be re-expressed here as easily as in the code under test.
    ///
    /// VERIFIED against UCD `UnicodeData.txt` and cross-checked against
    /// `HangulSyllableType.txt`, at BOTH 16.0 and 17.0, with identical results:
    /// `CHOSEONG` 125, `JUNGSEONG` 95, `JONGSEONG` 137, 357 positioned scalars,
    /// missing 0, extra 0. No scalar ANYWHERE carries one of the three name parts
    /// outside these three blocks, and none carries two of them — so a scalar this
    /// table does not cover occupies no syllable position, and every cell has one
    /// unambiguous answer.
    const JAMO_NAME_TABLE: &[(u32, &str)] = &[
        (
            0x1100,
            "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCC",
        ),
        (
            0x1140,
            "CCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCCVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVV",
        ),
        (
            0x1180,
            "VVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVVTTTTTTTTTTTTTTTTTTTTTTTT",
        ),
        (
            0x11C0,
            "TTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTT",
        ),
        (0xA960, "CCCCCCCCCCCCCCCCCCCCCCCCCCCCC..."),
        (
            0xD7B0,
            "VVVVVVVVVVVVVVVVVVVVVVV....TTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTTT",
        ),
        (0xD7F0, "TTTTTTTTTTTT...."),
    ];

    /// The position [`JAMO_NAME_TABLE`] assigns `c`, or `None` where its name
    /// carries no syllable-position part.
    fn position_from_unicode_names(c: char) -> Option<super::JamoPosition> {
        let cp = c as u32;
        for &(start, run) in JAMO_NAME_TABLE {
            let offset = cp.wrapping_sub(start) as usize;
            if cp >= start && offset < run.len() {
                return match run.as_bytes()[offset] {
                    b'C' => Some(super::JamoPosition::Leading),
                    b'V' => Some(super::JamoPosition::Medial),
                    b'T' => Some(super::JamoPosition::Trailing),
                    _ => None,
                };
            }
        }
        None
    }

    /// Renders a position for a failure message; [`super::JamoPosition`] carries
    /// no `Debug` and does not need one in production.
    fn label(p: Option<super::JamoPosition>) -> &'static str {
        match p {
            Some(super::JamoPosition::Leading) => "Leading",
            Some(super::JamoPosition::Medial) => "Medial",
            Some(super::JamoPosition::Trailing) => "Trailing",
            None => "None",
        }
    }

    /// **GUARD.** Every jamo sits in the position [`JAMO_NAME_TABLE`] reads off
    /// its Unicode name — a THIRD derivation, not merely consistency with the
    /// other transcribed table.
    ///
    /// The union guard above pins membership and cannot pin the SPLIT: moving the
    /// medial/trailing boundary one scalar leaves the union byte-identical, and
    /// `U+11A7` — a JUNGSEONG — would silently become a trailing consonant,
    /// over-refusing `U+115F U+11A7`. Adding a scalar to BOTH tables at once
    /// escapes it the same way. NARROWING the leading arm escapes it
    /// STRUCTURALLY: it matches only `Some(Medial | Trailing)`, so a leading jamo
    /// and an unclassified scalar are the same `false` to it. Deciding each
    /// position from [`JAMO_NAME_TABLE`] closes all three, over EVERY scalar
    /// rather than sampled points, so no enumeration of the interesting scalars
    /// stands in.
    ///
    /// **WHAT DEFEATS IT IS A PROPERTY, NOT A SITE COUNT — do not read a number
    /// here.** The expected value lives in the same repository as the code, so
    /// ONE commit reaches both sides of the comparison: ANY edit moving the
    /// [`super::jamo_position`] arms and [`JAMO_NAME_TABLE`] IN STEP passes.
    /// [`super::CONJOINING_JAMO`] need not follow, so those two sites alone
    /// suffice, whenever the edit either leaves
    /// [`super::JamoPosition::Medial`] ∪ [`super::JamoPosition::Trailing`]
    /// undisturbed, or stays on the leading side — where the union guard's
    /// `matches!` collapses Leading and None into the same `false`.
    ///
    /// Both routes are reachable, and one produces WRONG BEHAVIOUR. Moving
    /// `U+11A7` from the medial arm to the trailing arm and flipping its cell
    /// `V`→`T` leaves the union byte-identical; it is a JUNGSEONG, so filler-led
    /// `U+115F U+11A7` stops reading as an incomplete syllable and the name is
    /// refused as blank — the over-refusal [`super::carries_incomplete_syllable`]
    /// exists to prevent. Adding the unassigned `U+D7C8..=U+D7CA` to the leading
    /// arm and flipping their cells `.`→`C` crosses the Leading-versus-None
    /// collapse instead. Both leave every guard green over a false
    /// classification.
    ///
    /// **NO IN-REPO ORACLE CAN CLOSE THAT.** A fourth transcribed table would
    /// only add a fourth site to move in step. Closing it needs the UCD itself
    /// at build time, trading a silent-drift risk for a data dependency in the
    /// test.
    ///
    /// **WHAT IT DOES CLOSE IS EVERY SINGLE-SOURCE EDIT, and that is the value.**
    /// A split-point move in one arm, a drift in one table, and the leading-arm
    /// narrowing the union guard cannot see at all — the plausible refactors.
    #[test]
    fn hangul_position_spans_match_the_unicode_name_of_every_scalar() {
        for scalar in 0..=0x10_FFFF_u32 {
            let Some(c) = char::from_u32(scalar) else {
                continue;
            };
            let expected = position_from_unicode_names(c);
            assert!(
                super::jamo_position(c) == expected,
                "{c:?} is {} by Unicode name, {} by span",
                label(expected),
                label(super::jamo_position(c))
            );
        }
    }

    /// NFC composes a choseong-medial-final sequence into ONE syllable, so a full
    /// Old Hangul cluster and its precomposed spelling are the same profile —
    /// the composition identity rule, on the script the jamo class touches.
    #[test]
    fn a_conjoined_hangul_cluster_is_the_precomposed_syllable() {
        let cluster = ProfileName::parse("\u{1100}\u{1161}\u{11a8}").expect("cluster");
        let precomposed = ProfileName::parse("\u{ac01}").expect("precomposed");
        assert_eq!(cluster, precomposed);
        assert_eq!(cluster.as_str(), "\u{ac01}");
    }

    /// The normalisation dependency's UCD as of the last review of every
    /// transcribed span — [`super::DEFAULT_IGNORABLE`],
    /// [`super::NON_IGNORABLE_FORMAT`], [`super::CONJOINING_JAMO`] and the
    /// syllable-position spans in [`super::jamo_position`] — whose docstrings
    /// each record the scalar-set check they passed at this revision.
    const PINNED_UCD: (u8, u8, u8) = (17, 0, 0);

    /// Every transcribed span is a snapshot, and a UCD revision that ADDS a
    /// member to ANY of them leaves it silently permissive — minting the
    /// blank-looking key the refusal exists to stop — or, for the leading
    /// span, silently over-refusing a syllable spelled with a new choseong.
    /// Pinning the normalisation
    /// dependency's own UCD turns that into a build failure at the one event
    /// that can invalidate them. It does NOT detect a UCD release Hylla has not
    /// yet pulled: nothing in the build can see a Unicode version no dependency
    /// carries.
    #[test]
    fn transcribed_tables_are_pinned_to_the_reviewed_unicode_version() {
        assert_eq!(
            unicode_normalization::UNICODE_VERSION,
            PINNED_UCD,
            "normalisation dependency moved to a new UCD: re-transcribe ALL \
             THREE tables against it — the Default_Ignorable_Code_Point ranges \
             in DEFAULT_IGNORABLE, the General_Category=Cf minus \
             Default_Ignorable_Code_Point ranges in NON_IGNORABLE_FORMAT, and \
             the JUNGSEONG/JONGSEONG scalars in CONJOINING_JAMO, and the \
             CHOSEONG/JUNGSEONG/JONGSEONG position spans in jamo_position — \
             re-verify each against an independent source, then update \
             PINNED_UCD and every provenance docstring"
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
