//! One line of a log from any text: the one rule every log writer of ours escapes by.
//!
//! A character is written escaped when it is one of these:
//!
//! - a backslash;
//! - a control character, so a line break and a tab too;
//! - the line separator U+2028 or the paragraph separator U+2029;
//! - any other character that `str::escape_debug` does not write as itself after a letter. Those
//!   are the format characters such as U+202E and U+200B, the private-use characters such as
//!   U+E000, the unassigned characters and every space but the ASCII one.
//!
//! Every other character is written as itself. The two quote marks are never escaped. A combining
//! mark is judged after a letter, whatever stands before it, so the accent of a decomposed name
//! stays as written.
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
//! [`CUT_MARK`]: crate::one_line::CUT_MARK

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
    let mut after = [b'a'; 5];
    let len = 1 + c.encode_utf8(&mut after[1..]).len();
    !std::str::from_utf8(&after[..len]).is_ok_and(|s| s.escape_debug().count() == 2)
}

/// A text that displays as one line by the module's rule.
#[derive(Debug, Clone, Copy)]
pub struct OneLine<'a> {
    /// The part of the text that is written.
    kept: &'a str,
    /// Whether the text was longer than its cap.
    cut: bool,
}

impl<'a> OneLine<'a> {
    /// The whole of `text`, with no cap.
    #[must_use]
    pub const fn whole(text: &'a str) -> Self {
        Self {
            kept: text,
            cut: false,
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
            },
            None => Self::whole(text),
        }
    }
}

impl fmt::Display for OneLine<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for c in self.kept.chars() {
            if is_escaped(c) {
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

    #[test]
    fn a_text_under_the_cap_changes_only_by_its_escapes() {
        assert_eq!(cut_at("plain é text", 100), "plain é text");
        assert_eq!(cut_at("ééé", 3), "ééé");
        assert_eq!(cut_at("", 0), "");
        assert_eq!(cut_at("a\nb", 3), "a\\nb");
    }
}
