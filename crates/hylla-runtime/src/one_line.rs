//! One line of a log from any text: the one rule every log writer of ours escapes by.
//!
//! A character is written escaped when it is one of these:
//!
//! - a backslash;
//! - a control character, so a line break and a tab too;
//! - the line separator U+2028 or the paragraph separator U+2029;
//! - any other character that `char::escape_debug` escapes, except for the two quote marks
//!   and readable combining marks. Format characters, private-use and unassigned characters,
//!   and every space but the ASCII one stay escaped.
//!
//! String debug escaping hides even the accent in a decomposed name behind an escape.
//! We write marks from the Unicode category table as themselves wherever they occur, except
//! for invisible marks such as variation selectors, which must be visible in the log.
//!
//! An escaped character is written in its `char::escape_default` form: `\\` for a backslash,
//! `\n`, `\r` and `\t` for those three, and a form such as `\u{1b}` for any other. A line break is
//! never written raw and never as a space. So the text stays one line, holds nothing a terminal
//! or a viewer acts on, and each escape in it reads one way only.
//!
//! A writer with a cap cuts the text first, at that many characters, and only then escapes what
//! is kept. So a cut falls between two characters of the text and never splits an escape. A cut
//! text ends with [`CUT_MARK`]. Each writer gives its own cap.
//!
//! A line already written by the rule is never escaped again: [`OneLine::written_cut_at`] keeps
//! each backslash of it as it stands and only cuts it, before an escape the cap would split.
//!
//! [`CUT_MARK`]: crate::one_line::CUT_MARK
//! [`OneLine::written_cut_at`]: crate::one_line::OneLine::written_cut_at

use std::fmt::{self, Write as _};

/// What a cut text ends with.
pub const CUT_MARK: &str = " [cut]";

/// Whether the rule writes `c` escaped; the module doc states the rule.
#[must_use]
pub fn is_escaped(c: char) -> bool {
    if c.is_control() || matches!(c, '\\' | '\u{2028}' | '\u{2029}') {
        return true;
    }
    if matches!(c, '\'' | '"') {
        return false;
    }
    c.escape_debug().len() != 1 && !readable_mark(c)
}

fn readable_mark(c: char) -> bool {
    use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory};

    // The grapheme joiner, Khmer inherent vowels and variation selectors are marks too,
    // but leaving them raw would hide differences between names in the log.
    let invisible = matches!(
        c,
        '\u{34f}' | '\u{17b4}'..='\u{17b5}' | '\u{180b}'..='\u{180d}' | '\u{180f}'
            | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}'
    );
    !invisible && c.general_category_group() == GeneralCategoryGroup::Mark
}

/// A text that displays as one line by the module's rule.
#[derive(Debug, Clone, Copy)]
pub struct OneLine<'a> {
    /// The part of the text that is written.
    kept: &'a str,
    /// Whether the text was longer than its cap.
    cut: bool,
    /// Whether the text is already written by the rule, so a backslash in it stays as it is.
    written: bool,
}

impl<'a> OneLine<'a> {
    /// The whole of `text`, with no cap.
    #[must_use]
    pub const fn whole(text: &'a str) -> Self {
        Self {
            kept: text,
            cut: false,
            written: false,
        }
    }

    /// The first `cap` characters of `text`, counted before any is escaped, then [`CUT_MARK`]
    /// when the text was longer.
    #[must_use]
    pub fn cut_at(text: &'a str, cap: usize) -> Self {
        match text.char_indices().nth(cap) {
            Some((end, _)) => Self {
                kept: &text[..end],
                cut: true,
                written: false,
            },
            None => Self::whole(text),
        }
    }

    /// The start of `line`, a text already written by the rule, then [`CUT_MARK`] when the line
    /// was longer than `cap` characters, counted as written.
    ///
    /// A backslash of the line is kept as it is, so no escape is escaped again. A cut never
    /// splits an escape: an escape the cap would split is left out whole. An escape is a
    /// backslash with the character after it; `\u{` runs to its closing brace; and `\x` takes
    /// its two hex digits, the form a path's `Debug` writes for a byte that is no text.
    ///
    /// Any other character the rule escapes is still escaped here. So the result is one line
    /// even when the line was not written by the rule after all.
    #[must_use]
    pub fn written_cut_at(line: &'a str, cap: usize) -> Self {
        let end = written_cut(line, cap);
        Self {
            kept: &line[..end.unwrap_or(line.len())],
            cut: end.is_some(),
            written: true,
        }
    }
}

/// Where a written line is cut to keep at most `cap` of its characters and every kept escape
/// whole: the byte offset of the first unit left out, or `None` when the whole line fits.
fn written_cut(line: &str, cap: usize) -> Option<usize> {
    let mut chars = line.char_indices();
    let mut kept = 0_usize;
    while let Some((start, c)) = chars.next() {
        let tail = if c == '\\' {
            escape_tail(chars.as_str())
        } else {
            0
        };
        kept += 1 + tail;
        if kept > cap {
            return Some(start);
        }
        if tail > 0 {
            chars.nth(tail - 1);
        }
    }
    None
}

/// How many characters of `after`, the text after a backslash, belong to that backslash's escape.
fn escape_tail(after: &str) -> usize {
    let mut chars = after.chars();
    match chars.next() {
        None => 0,
        Some('u') if chars.next() == Some('{') => after
            .chars()
            .position(|c| c == '}')
            .map_or_else(|| after.chars().count(), |brace| brace + 1),
        Some('x') => 1 + chars.take(2).take_while(char::is_ascii_hexdigit).count(),
        Some(_) => 1,
    }
}

impl fmt::Display for OneLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for c in self.kept.chars() {
            let kept_backslash = self.written && c == '\\';
            if is_escaped(c) && !kept_backslash {
                write!(f, "{}", c.escape_default())?;
            } else {
                f.write_char(c)?;
            }
        }
        if self.cut {
            f.write_str(CUT_MARK)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whole(text: &str) -> String {
        OneLine::whole(text).to_string()
    }

    fn cut_at(text: &str, cap: usize) -> String {
        OneLine::cut_at(text, cap).to_string()
    }

    #[test]
    fn a_backslash_u_text_and_a_real_esc_read_differently() {
        let literal = whole("\\u{1b}");
        let real = whole("\u{1b}");

        assert_eq!(literal, "\\\\u{1b}");
        assert_eq!(real, "\\u{1b}");
        assert_ne!(literal, real);
    }

    #[test]
    fn a_backslash_and_n_reads_apart_from_a_line_break() {
        assert_eq!(whole("full\\nforged"), "full\\\\nforged");
        assert_eq!(whole("full\nforged"), "full\\nforged");
    }

    #[test]
    fn a_control_character_is_written_in_a_visible_form() {
        assert_eq!(
            whole("red\u{1b}[31m\0end\tx"),
            "red\\u{1b}[31m\\u{0}end\\tx"
        );
    }

    #[test]
    fn the_line_and_paragraph_separators_are_never_raw() {
        let line = whole("a\u{2028}b\u{2029}c");

        assert_eq!(line, "a\\u{2028}b\\u{2029}c");
        assert!(!line.contains('\u{2028}'), "{line}");
        assert!(!line.contains('\u{2029}'), "{line}");
    }

    #[test]
    fn format_characters_are_escaped() {
        assert_eq!(whole("c\u{202e}d\u{200b}e"), "c\\u{202e}d\\u{200b}e");
    }

    #[test]
    fn a_space_that_is_not_ascii_and_an_unassigned_character_are_escaped() {
        assert_eq!(whole("a b\u{a0}c"), "a b\\u{a0}c");
        assert_eq!(whole("a\u{378}b"), "a\\u{378}b");
    }

    #[test]
    fn a_private_use_character_is_escaped() {
        assert_eq!(whole("a\u{e000}b"), "a\\u{e000}b");
    }

    #[test]
    fn a_combining_mark_after_its_letter_is_written_as_itself() {
        assert_eq!(whole("cafe\u{301}"), "cafe\u{301}");
    }

    #[test]
    fn invisible_marks_stay_visible_as_escapes_beside_readable_marks() {
        for (text, expected) in [
            ("a\u{34e}\u{34f}\u{350}", "a\u{34e}\\u{34f}\u{350}"),
            ("ក\u{17b4}\u{17b5}\u{17b6}", "ក\\u{17b4}\\u{17b5}\u{17b6}"),
            (
                "a\u{180b}\u{180c}\u{180d}\u{180f}",
                "a\\u{180b}\\u{180c}\\u{180d}\\u{180f}",
            ),
            ("a\u{fe00}\u{fe0f}", "a\\u{fe00}\\u{fe0f}"),
            ("a\u{e0100}\u{e01ef}", "a\\u{e0100}\\u{e01ef}"),
            ("a\u{20dd}\u{200c}", "a\u{20dd}\\u{200c}"),
        ] {
            assert_eq!(whole(text), expected, "{text:?}");
        }
    }

    #[test]
    fn a_quote_mark_is_written_as_itself() {
        assert_eq!(whole("it's \"so\""), "it's \"so\"");
    }

    #[test]
    fn a_line_break_is_written_as_an_escape() {
        let line = whole("first\nsecond\r\nthird");

        assert_eq!(line, "first\\nsecond\\r\\nthird");
        assert!(!line.contains(['\n', '\r', ' ']), "{line}");
    }

    #[test]
    fn a_cut_ends_with_a_whole_escape_then_the_mark() {
        let line = cut_at(&"\u{1b}".repeat(8), 3);

        assert_eq!(line, format!("{}{CUT_MARK}", "\\u{1b}".repeat(3)));
        assert_eq!(CUT_MARK, " [cut]");
    }

    #[test]
    fn a_cut_falls_between_two_characters_of_the_text() {
        assert_eq!(cut_at("ééé", 2), "éé [cut]");
        assert_eq!(cut_at("a", 0), " [cut]");
    }

    fn written(line: &str, cap: usize) -> String {
        OneLine::written_cut_at(line, cap).to_string()
    }

    #[test]
    fn a_written_line_is_not_escaped_again() {
        let line = whole("first\nsecond\\third\u{1b}");

        assert_eq!(line, "first\\nsecond\\\\third\\u{1b}");
        assert_eq!(written(&line, 100), line);
        assert_eq!(written(&line, line.chars().count()), line);
        assert_eq!(written("", 0), "");
    }

    #[test]
    fn a_written_line_is_cut_before_an_escape_the_cap_would_split() {
        let line = "ab\\u{1b}cd";

        for cap in 2..8 {
            assert_eq!(written(line, cap), "ab [cut]", "cap {cap}");
        }
        assert_eq!(written(line, 8), "ab\\u{1b} [cut]");
        assert_eq!(written(line, 9), "ab\\u{1b}c [cut]");
        assert_eq!(written(line, 10), line);
        assert_eq!(written("a\\nb", 2), "a [cut]");
        assert_eq!(written("a\\nb", 3), "a\\n [cut]");
        assert_eq!(written("a", 0), " [cut]");
    }

    #[test]
    fn a_written_backslash_pair_is_one_escape_and_the_letter_after_it_is_text() {
        let line = whole("a\\n");

        assert_eq!(line, "a\\\\n");
        assert_eq!(written(&line, 2), "a [cut]");
        assert_eq!(written(&line, 3), "a\\\\ [cut]");
        assert_eq!(written(&line, 4), line);
    }

    #[test]
    fn a_byte_escape_of_a_path_is_cut_whole() {
        let line = "a\\xFFb";

        for cap in 1..5 {
            assert_eq!(written(line, cap), "a [cut]", "cap {cap}");
        }
        assert_eq!(written(line, 5), "a\\xFF [cut]");
        assert_eq!(written(line, 6), line);
    }

    #[test]
    fn an_escape_with_no_closing_brace_is_kept_or_left_out_whole() {
        let line = "a\\u{1b";

        assert_eq!(written(line, 5), "a [cut]");
        assert_eq!(written(line, 6), line);
    }

    #[test]
    fn a_line_break_in_a_line_said_to_be_written_is_still_escaped() {
        assert_eq!(written("a\nb\u{2028}c", 100), "a\\nb\\u{2028}c");
    }

    #[test]
    fn a_text_under_the_cap_changes_only_by_its_escapes() {
        assert_eq!(cut_at("plain é text", 100), "plain é text");
        assert_eq!(cut_at("ééé", 3), "ééé");
        assert_eq!(cut_at("", 0), "");
        assert_eq!(cut_at("a\nb", 3), "a\\nb");
    }
}
