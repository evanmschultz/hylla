//! Resolving a tokenizer only checks its name: `hylla serve` resolves one at
//! every start, and building the cl100k vocabulary costs far more than the
//! rest of a start. The vocabulary is built on the first count.
//!
//! One test in its own binary, because the vocabulary is built once per
//! process: a sibling test that counted first would hide an eager build.

use hylla_llm::{CL100K_BASE, LlmError, TokenCounter};

#[test]
fn resolving_builds_no_vocabulary_and_the_first_count_builds_it() {
    let counter = TokenCounter::resolve(CL100K_BASE).expect("cl100k is wired");
    assert!(
        !TokenCounter::vocabulary_loaded(),
        "resolving the tokenizer built its vocabulary"
    );
    assert!(matches!(
        TokenCounter::resolve("o200k_base"),
        Err(LlmError::UnknownTokenizer { name }) if name == "o200k_base"
    ));

    // The published cl100k counts, the same values the eager counter gave.
    for (text, tokens) in [
        ("antidisestablishmentarianism", 6),
        ("2 + 2 = 4", 7),
        ("お誕生日おめでとう", 9),
        ("", 0),
    ] {
        assert_eq!(counter.count(text), tokens, "{text}");
    }
    assert!(TokenCounter::vocabulary_loaded());
}
