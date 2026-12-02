//! Words as the board's full-text index reads them. The index's tokenizer is
//! SQLite's `unicode61` with `remove_diacritics 1`; the whole board read
//! checks a hit's words with [`fold`] and [`in_word`], so both reads find the
//! same words in the same text and a search answers alike from either.
//!
//! The tables are SQLite's own, from `fts5_unicode2.c` (`fts5_remove_diacritic`
//! and `sqlite3Fts5UnicodeIsdiacritic`), as bundled with SQLite 3.54.1. They
//! are generated there from the Unicode data, so they are copied, not derived:
//! a letter the tokenizer leaves alone stays as it is here too.

/// Whether `c` continues a word: a letter or digit, or a combining accent the
/// index takes into the word it follows and then drops.
pub(super) fn in_word(c: char) -> bool {
    c.is_alphanumeric() || is_index_diacritic(c)
}

/// `word` lowercased, each accent the index removes removed.
pub(super) fn fold(word: &str) -> String {
    word.to_lowercase().chars().filter_map(unaccent).collect()
}

/// Marks a base letter that carries two accents. Option 1 of
/// `remove_diacritics` keeps such a letter whole; only option 2 folds it.
const TWO_MARKS: u8 = 0x80;

/// Ranges of code points that share one base letter, sorted: each entry is
/// the first code point shifted left by three, its low three bits how many
/// code points follow it in the range.
const RANGES: [u16; 126] = [
    0, 1797, 1848, 1859, 1891, 1928, 1940, 1995, 2024, 2040, 2060, 2110, 2168, 2206, 2264, 2286,
    2344, 2383, 2472, 2488, 2516, 2596, 2668, 2732, 2782, 2842, 2894, 2954, 2984, 3000, 3028, 3336,
    3456, 3696, 3712, 3728, 3744, 3766, 3832, 3896, 3912, 3928, 3944, 3968, 4008, 4040, 4056, 4106,
    4138, 4170, 4202, 4234, 4266, 4296, 4312, 4344, 4408, 4424, 4442, 4472, 4488, 4504, 6148, 6198,
    6264, 6280, 6360, 6429, 6505, 6529, 61448, 61468, 61512, 61534, 61592, 61610, 61642, 61672,
    61688, 61704, 61726, 61784, 61800, 61816, 61836, 61880, 61896, 61914, 61948, 61998, 62062,
    62122, 62154, 62184, 62200, 62218, 62252, 62302, 62364, 62410, 62442, 62478, 62536, 62554,
    62584, 62604, 62640, 62648, 62656, 62664, 62730, 62766, 62830, 62890, 62924, 62974, 63032,
    63050, 63082, 63118, 63182, 63242, 63274, 63310, 63368, 63390,
];

/// The base letter of each range in [`RANGES`], or 0 for a combining accent,
/// which the index drops.
const BASES: [u8; 126] = [
    0,
    b'a',
    b'c',
    b'e',
    b'i',
    b'n',
    b'o',
    b'u',
    b'y',
    b'y',
    b'a',
    b'c',
    b'd',
    b'e',
    b'e',
    b'g',
    b'h',
    b'i',
    b'j',
    b'k',
    b'l',
    b'n',
    b'o',
    b'r',
    b's',
    b't',
    b'u',
    b'u',
    b'w',
    b'y',
    b'z',
    b'o',
    b'u',
    b'a',
    b'i',
    b'o',
    b'u',
    b'u' | TWO_MARKS,
    b'a' | TWO_MARKS,
    b'g',
    b'k',
    b'o',
    b'o' | TWO_MARKS,
    b'j',
    b'g',
    b'n',
    b'a' | TWO_MARKS,
    b'a',
    b'e',
    b'i',
    b'o',
    b'r',
    b'u',
    b's',
    b't',
    b'h',
    b'a',
    b'e',
    b'o' | TWO_MARKS,
    b'o',
    b'o' | TWO_MARKS,
    b'y',
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    0,
    b'a',
    b'b',
    b'c' | TWO_MARKS,
    b'd',
    b'd',
    b'e' | TWO_MARKS,
    b'e',
    b'e' | TWO_MARKS,
    b'f',
    b'g',
    b'h',
    b'h',
    b'i',
    b'i' | TWO_MARKS,
    b'k',
    b'l',
    b'l' | TWO_MARKS,
    b'l',
    b'm',
    b'n',
    b'o' | TWO_MARKS,
    b'p',
    b'r',
    b'r' | TWO_MARKS,
    b'r',
    b's',
    b's' | TWO_MARKS,
    b't',
    b'u',
    b'u' | TWO_MARKS,
    b'v',
    b'w',
    b'w',
    b'x',
    b'y',
    b'z',
    b'h',
    b't',
    b'w',
    b'y',
    b'a',
    b'a' | TWO_MARKS,
    b'a' | TWO_MARKS,
    b'a' | TWO_MARKS,
    b'e',
    b'e' | TWO_MARKS,
    b'e' | TWO_MARKS,
    b'i',
    b'o',
    b'o' | TWO_MARKS,
    b'o' | TWO_MARKS,
    b'o' | TWO_MARKS,
    b'u',
    b'u' | TWO_MARKS,
    b'u' | TWO_MARKS,
    b'y',
];

/// `c`, a lowercase code point, as the index stores it: its base letter when
/// it carries one accent, `None` when it is a combining accent, else itself.
fn unaccent(c: char) -> Option<char> {
    let code = u32::from(c);
    if !(128..65_536).contains(&code) {
        return Some(c);
    }
    let key = (code << 3) | 7;
    // The first entry is 0, so some entry is at or below every key.
    let at = RANGES.partition_point(|entry| u32::from(*entry) <= key) - 1;
    let entry = u32::from(RANGES[at]);
    let base = BASES[at];
    if base & TWO_MARKS != 0 || code > (entry >> 3) + (entry & 7) {
        return Some(c);
    }
    (base != 0).then_some(char::from(base))
}

/// Whether `c` is one of the combining accents the tokenizer reads as part of
/// a word, U+0300 to U+0331 by its two masks.
fn is_index_diacritic(c: char) -> bool {
    const LOW: u32 = 0x0802_9FDF;
    const HIGH: u32 = 0x0003_61F8;
    let code = u32::from(c);
    match code {
        768..800 => LOW & (1 << (code - 768)) != 0,
        800..=817 => HIGH & (1 << (code - 800)) != 0,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{BASES, RANGES};

    /// The letters the whole read folded before it followed the index.
    const FOLDED_BEFORE: &str =
        "àáâãäåāăąçćĉċčďđèéêëēĕėęěĝğġģĥħìíîïĩīĭįıĵķĺļľŀłñńņňòóôõöøōŏőŕŗřśŝşšţťŧùúûüũūŭůűųŵýÿŷźżž";

    /// Every code point the tokenizer's table names, the letters the whole
    /// read folded before, the accents U+0300 to U+0331, and an ASCII
    /// letter, each alone, inside a word and uppercased, gives the same words
    /// through SQLite's own tokenizer, as the board's index sets it, and
    /// through [`super::super::words`].
    #[test]
    fn the_words_are_the_indexs_words_for_every_letter_it_folds() {
        let mut letters: BTreeSet<char> = FOLDED_BEFORE.chars().collect();
        for entry in RANGES.iter().skip(1) {
            let first = u32::from(*entry) >> 3;
            for code in first..=first + u32::from(*entry & 7) {
                letters.extend(char::from_u32(code));
            }
        }
        letters.extend((0x300..=0x331).filter_map(char::from_u32));
        letters.insert('q');
        assert_eq!(RANGES.len(), BASES.len());
        assert!(letters.len() > 400, "{} letters", letters.len());

        let conn = rusqlite::Connection::open_in_memory().expect("open");
        conn.execute_batch(
            "CREATE VIRTUAL TABLE t USING fts5(text, tokenize='unicode61 remove_diacritics 1');
             CREATE VIRTUAL TABLE v USING fts5vocab(t, instance);",
        )
        .expect("index");
        let texts: Vec<String> = letters
            .iter()
            .map(|c| format!("q{c}q {c} {}q", c.to_uppercase()))
            .collect();
        for (row, text) in texts.iter().enumerate() {
            conn.execute(
                "INSERT INTO t(rowid, text) VALUES (?1, ?2)",
                rusqlite::params![i64::try_from(row).expect("row"), text],
            )
            .expect("insert");
        }
        let mut indexed: BTreeMap<usize, BTreeSet<String>> = BTreeMap::new();
        let mut terms = conn.prepare("SELECT doc, term FROM v").expect("vocab");
        let rows = terms
            .query_map([], |row| {
                Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
            })
            .expect("terms");
        for found in rows {
            let (doc, term) = found.expect("term");
            indexed
                .entry(usize::try_from(doc).expect("doc"))
                .or_default()
                .insert(term);
        }
        let differ: Vec<String> = texts
            .iter()
            .enumerate()
            .filter_map(|(row, text)| {
                let index = indexed.remove(&row).unwrap_or_default();
                let read = super::super::words(text);
                (index != read).then(|| format!("{text:?}: index {index:?}, read {read:?}"))
            })
            .collect();
        assert!(differ.is_empty(), "{}", differ.join("\n"));
    }

    /// A letter with two accents is kept whole, as option 1 keeps it, and a
    /// stroke letter has no base letter to fold to.
    #[test]
    fn option_one_folds_one_accent_only() {
        assert_eq!(super::fold("Timișoara"), "timisoara");
        assert_eq!(super::fold("ạ"), "a");
        assert_eq!(super::fold("ấ"), "ấ");
        assert_eq!(super::fold("łódź"), "łodz");
        assert_eq!(super::fold("e\u{301}"), "e");
    }
}
