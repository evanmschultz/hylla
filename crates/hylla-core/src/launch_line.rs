//! Builds the one line the core types into a new terminal to start a program with its words.
//!
//! The caller gives the program as an absolute path and each word apart, never one joined
//! string, so no word can become two and nothing in a word is read as shell syntax. The line is
//! the program's path and then each word, joined by one space and quoted by the rule below. It is
//! plain ASCII with no line end, so the line writer's own check lets it through.
//!
//! # The quoting rule
//!
//! The line must be read as the same words by POSIX `sh`, `bash`, `zsh` (also with its
//! `RC_QUOTES` option on) and `fish`. Each word, the program's path among them, is written as
//! pieces:
//!
//! - each single quote stands outside quotes, written as a backslash and the quote: `\'`;
//! - each backslash stands outside quotes, written as two backslashes: `\\`;
//! - each run of other bytes, as long as it goes, stands inside one pair of single quotes.
//!
//! The pieces of one word are joined with nothing between them, and the words are joined by one
//! space. Inside single quotes all four shells take each byte as it is, with two exceptions:
//! `fish` reads a backslash before a quote or a backslash as an escape, and `zsh` with
//! `RC_QUOTES` reads two quotes in a row as one quote. A quoted run here holds no quote and no
//! backslash, so neither applies. The plainer form, which closes the quote, writes `\'` and opens
//! the quote again, leaves each backslash inside the quotes: `fish` then reads a word that ends
//! in a backslash as running on into the next word, and that word's text runs as a command.
//!
//! An empty argument is one empty pair of quotes, separate from the other words. Within a
//! nonempty word, a run takes every byte up to the next quote or backslash, so a
//! closing quote is always followed by a backslash, a space or the line's end, never by an
//! opening quote. The one place two quote bytes touch is an escaped quote followed by the opening
//! quote of a run, as in `\''a'`: the first of them stands outside quotes, where `RC_QUOTES`
//! does not apply.

use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Why a launch line was not built. Each is fixed words: none holds the program's path or a
/// word. A word is named by its place among the words, counted from one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum LaunchLineError {
    /// The program's path was empty or did not start at the root. A path from anywhere else is
    /// looked up or read against the shell's own folder, which can start another program.
    #[error("the program is not an absolute path")]
    ProgramNotAbsolute,
    /// The program's path held a byte outside 0x20 to 0x7e.
    #[error("the program's path holds a byte that is not a plain character")]
    ProgramNotPlain,
    /// The word at this place was empty. A shell can drop an empty word, or read it as part of
    /// another.
    #[error("word {0} is empty")]
    EmptyWord(usize),
    /// The word at this place held a byte outside 0x20 to 0x7e. A terminal or a shell can act on
    /// such a byte instead of typing it.
    #[error("word {0} holds a byte that is not a plain character")]
    WordNotPlain(usize),
}

/// The line that starts `program` with `words`, quoted by the rule in this module's docs, as
/// ASCII bytes with no line end.
///
/// It refuses, with the first refusal it finds: a program path that is empty or not absolute; a
/// program path or a word with a byte outside 0x20 to 0x7e; an empty word. The program is
/// checked first, then the words in order. A word of only spaces is a word, and is kept.
pub fn launch_line<W: AsRef<[u8]>>(
    program: &Path,
    words: &[W],
) -> Result<Vec<u8>, LaunchLineError> {
    let program = program.as_os_str().as_bytes();
    if !program.starts_with(b"/") {
        return Err(LaunchLineError::ProgramNotAbsolute);
    }
    if !plain(program) {
        return Err(LaunchLineError::ProgramNotPlain);
    }
    for (at, word) in words.iter().enumerate() {
        let word = word.as_ref();
        if word.is_empty() {
            return Err(LaunchLineError::EmptyWord(at + 1));
        }
        if !plain(word) {
            return Err(LaunchLineError::WordNotPlain(at + 1));
        }
    }
    let mut line = Vec::new();
    quote(&mut line, program);
    for word in words {
        line.push(b' ');
        quote(&mut line, word.as_ref());
    }
    Ok(line)
}

/// Whether every byte is a plain character, from 0x20 to 0x7e.
fn plain(bytes: &[u8]) -> bool {
    bytes.iter().all(|byte| (0x20..=0x7e).contains(byte))
}

/// Writes `word` to `line` by the quoting rule: each quote and each backslash after a
/// backslash, outside quotes, and each run of other bytes inside one pair of quotes.
pub(crate) fn quote(line: &mut Vec<u8>, word: &[u8]) {
    if word.is_empty() {
        line.extend_from_slice(b"''");
        return;
    }
    let mut start = 0;
    for (at, &byte) in word.iter().enumerate() {
        if matches!(byte, b'\'' | b'\\') {
            quoted(line, &word[start..at]);
            line.extend_from_slice(&[b'\\', byte]);
            start = at + 1;
        }
    }
    quoted(line, &word[start..]);
}

/// Writes `run` inside one pair of single quotes, or nothing when it is empty.
fn quoted(line: &mut Vec<u8>, run: &[u8]) {
    if !run.is_empty() {
        line.push(b'\'');
        line.extend_from_slice(run);
        line.push(b'\'');
    }
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::time::Duration;

    use super::*;
    use crate::open_and_type::refusal;

    /// The program every row starts.
    const PROGRAM: &str = "/bin/p";

    /// Marks every refused input, so a test can tell whether an error's text holds it.
    const MARK: &str = "zq7mark";

    fn built(words: &[&str]) -> Vec<u8> {
        launch_line(Path::new(PROGRAM), words).expect("the words are plain")
    }

    /// It fails when the line is not what the line writer sends, or when two quotes stand side
    /// by side anywhere but where the first is escaped by a backslash. Inside a quoted run
    /// `RC_QUOTES` would read them as one quote.
    fn writable(line: &[u8]) {
        assert_eq!(
            refusal(line, Duration::from_secs(1)),
            None,
            "the line writer refuses {:?}",
            String::from_utf8_lossy(line)
        );
        for (at, pair) in line.windows(2).enumerate() {
            if pair == b"''" {
                let escapes = line[..at]
                    .iter()
                    .rev()
                    .take_while(|byte| **byte == b'\\')
                    .count();
                assert!(
                    escapes % 2 == 1,
                    "two quotes side by side at byte {at} of {:?}",
                    String::from_utf8_lossy(line)
                );
            }
        }
    }

    /// It fails when a hostile word does not come out as exactly these bytes, or when such a line
    /// would not pass the line writer's check.
    #[test]
    fn each_hostile_word_is_quoted_to_exactly_these_bytes() {
        let rows: [(&[&str], &[u8]); 21] = [
            (&[], br"'/bin/p'"),
            (&["'"], br"'/bin/p' \'"),
            (&["''"], br"'/bin/p' \'\'"),
            (&[r"\"], br"'/bin/p' \\"),
            (&[r"\'"], br"'/bin/p' \\\'"),
            (&[r"x\"], br"'/bin/p' 'x'\\"),
            (&[r"x\", ";touch p;#"], br"'/bin/p' 'x'\\ ';touch p;#'"),
            (&["!!"], br"'/bin/p' '!!'"),
            (&["$(touch p)"], br"'/bin/p' '$(touch p)'"),
            (&["`touch p`"], br"'/bin/p' '`touch p`'"),
            (&[";"], br"'/bin/p' ';'"),
            (&["*"], br"'/bin/p' '*'"),
            (&["~"], br"'/bin/p' '~'"),
            (&["-n"], br"'/bin/p' '-n'"),
            (&[" "], br"'/bin/p' ' '"),
            (&[r"a'\'b\\"], br"'/bin/p' 'a'\'\\\''b'\\\\"),
            (&["   "], br"'/bin/p' '   '"),
            (&["'a'"], br"'/bin/p' \''a'\'"),
            (&[r#""$HOME""#], br#"'/bin/p' '"$HOME"'"#),
            (&["a", "b c"], br"'/bin/p' 'a' 'b c'"),
            (&[r"%s\n"], br"'/bin/p' '%s'\\'n'"),
        ];
        for (words, want) in rows {
            let line = built(words);
            assert_eq!(
                String::from_utf8_lossy(&line),
                String::from_utf8_lossy(want),
                "the words {words:?}"
            );
            writable(&line);
        }
    }

    /// It fails when the program's path is not quoted by the same rule as a word.
    #[test]
    fn the_program_s_path_is_quoted_by_the_same_rule() {
        let line = launch_line(Path::new(r"/opt/it's\p"), &["-x"]).expect("a plain path");
        assert_eq!(String::from_utf8_lossy(&line), r"'/opt/it'\''s'\\'p' '-x'");
        writable(&line);
    }

    /// It fails when a word of every plain character, or a long word of quotes and backslashes,
    /// builds a line that the line writer refuses or that puts two quotes side by side.
    #[test]
    fn every_plain_character_builds_a_writable_line() {
        let every: String = (0x20_u8..=0x7e).map(char::from).collect();
        let long = r"'\a".repeat(300);
        let line = built(&[every.as_str(), long.as_str(), "''''", r"\\\\"]);
        writable(&line);
    }

    /// It fails when a refusal names the wrong input, or holds any of its text.
    #[test]
    fn each_refusal_names_its_input_and_holds_none_of_its_text() {
        use super::LaunchLineError::{
            EmptyWord, ProgramNotAbsolute, ProgramNotPlain, WordNotPlain,
        };

        let relative = format!("{MARK}/p");
        let tab = format!("/bin/{MARK}\tp");
        let accented = format!("/bin/{MARK}\u{e9}");
        let not_utf8 = [b"/bin/".as_slice(), MARK.as_bytes(), b"\xff"].concat();
        let not_utf8 = Path::new(OsStr::from_bytes(&not_utf8));
        let named = format!("/bin/{MARK}");
        let named = Path::new(&named);
        let line_end = format!("{MARK}\n");
        let line_end = line_end.as_str();
        let delete = format!("{MARK}\x7f");
        let delete = delete.as_str();
        let carriage = format!("{MARK}\r");
        let carriage = carriage.as_str();
        let accent = format!("caf\u{e9}{MARK}");
        let accent = accent.as_str();
        let cases: [(&Path, Vec<&str>, LaunchLineError); 12] = [
            (Path::new(""), vec![], ProgramNotAbsolute),
            (Path::new(&relative), vec![], ProgramNotAbsolute),
            (Path::new("./p"), vec![], ProgramNotAbsolute),
            (Path::new("~/p"), vec![], ProgramNotAbsolute),
            (Path::new(&tab), vec![], ProgramNotPlain),
            (Path::new(&accented), vec![], ProgramNotPlain),
            (not_utf8, vec![], ProgramNotPlain),
            (named, vec![MARK, ""], EmptyWord(2)),
            (named, vec!["", line_end], EmptyWord(1)),
            (named, vec![line_end], WordNotPlain(1)),
            (named, vec![MARK, MARK, accent, delete], WordNotPlain(3)),
            (Path::new(&tab), vec![carriage, ""], ProgramNotPlain),
        ];
        for (program, words, want) in cases {
            let got = launch_line(program, &words);
            assert_eq!(got, Err(want), "{program:?} with {words:?}");
            for text in [format!("{want:?}"), format!("{want:#?}"), want.to_string()] {
                assert!(!text.contains(MARK), "the refusal says {text:?}");
            }
        }
        assert_eq!(EmptyWord(2).to_string(), "word 2 is empty");
        assert_eq!(
            WordNotPlain(3).to_string(),
            "word 3 holds a byte that is not a plain character"
        );
    }
}
