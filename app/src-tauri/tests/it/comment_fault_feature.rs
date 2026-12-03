//! Fault controls must exist in the test build and not in the shipped build.

const FAULT_EVENTS: [&str; 15] = [
    "wdio-hold-comment-confirmation",
    "wdio-release-comment-confirmation",
    "wdio-comment-confirmation-armed",
    "wdio-fail-next-card-read",
    "wdio-card-read-failure-armed",
    "wdio-card-read-failed",
    "wdio-drop-comment-before-write",
    "wdio-comment-transport-armed",
    "wdio transport response dropped before write",
    "HYLLA_WDIO_BOARD_REFRESH_CARD",
    "wdio-board-refresh-arm",
    "wdio-board-refresh-armed",
    "wdio-board-refresh-clear",
    "wdio-board-refresh-cleared",
    "wdio: owned board refresh failed",
];

#[test]
fn comment_confirmation_fault_events_follow_the_wdio_feature() {
    let binary = std::fs::read(env!("CARGO_BIN_EXE_hylla-app")).expect("read app binary");
    let words: Vec<&[u8]> = FAULT_EVENTS.iter().map(|event| event.as_bytes()).collect();
    let found = words_present(&binary, &words);
    for (event, present) in FAULT_EVENTS.iter().zip(found) {
        assert_eq!(present, cfg!(feature = "wdio"), "fault event {event}");
    }
}

/// Reports, for each word, whether it occurs in `haystack`. One pass over the haystack serves
/// every word, because the haystack is the whole app binary, hundreds of megabytes, and this test
/// runs unoptimized. An empty word counts as present.
fn words_present(haystack: &[u8], words: &[&[u8]]) -> Vec<bool> {
    let mut found: Vec<bool> = words.iter().map(|word| word.is_empty()).collect();
    let mut by_first_byte: Vec<Vec<usize>> = vec![Vec::new(); 256];
    for (index, word) in words.iter().enumerate() {
        if let Some(&first) = word.first() {
            by_first_byte[usize::from(first)].push(index);
        }
    }
    let mut missing = found.iter().filter(|present| !**present).count();
    for (start, &byte) in haystack.iter().enumerate() {
        if missing == 0 {
            break;
        }
        for &index in &by_first_byte[usize::from(byte)] {
            if !found[index] && haystack[start..].starts_with(words[index]) {
                found[index] = true;
                missing -= 1;
            }
        }
    }
    found
}

/// A case's name, its haystack, its words, and whether each word is present.
type Case = (
    &'static str,
    &'static [u8],
    &'static [&'static [u8]],
    &'static [bool],
);

#[test]
fn words_present_finds_each_word_in_one_pass() {
    let cases: [Case; 8] = [
        ("found at start", b"armed rest", &[b"armed"], &[true]),
        ("found at end", b"rest armed", &[b"armed"], &[true]),
        ("whole haystack", b"armed", &[b"armed"], &[true]),
        (
            "overlapping words",
            b"xabcdx",
            &[b"abc", b"bcd"],
            &[true, true],
        ),
        (
            "a word that is a prefix of another",
            b"refresh-arm.",
            &[b"refresh-arm", b"refresh-armed"],
            &[true, false],
        ),
        (
            "the longer word holds the shorter",
            b"refresh-armed",
            &[b"refresh-arm", b"refresh-armed"],
            &[true, true],
        ),
        (
            "absent, cut at the end",
            b"xx arme",
            &[b"armed", b"zz"],
            &[false, false],
        ),
        ("empty haystack", b"", &[b"armed"], &[false]),
    ];
    for (name, haystack, words, expected) in cases {
        assert_eq!(words_present(haystack, words), expected, "case: {name}");
    }
}
