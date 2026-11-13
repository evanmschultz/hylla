//! Real embedding-input token counting for the Em1 guard (unit Em1w).
//!
//! Why: [`crate::guard::guard_embed`] takes an INJECTED `count_tokens` and takes
//! no tokenizer dependency itself. This module supplies the REAL counter the
//! embedding consumers inject — a per-model tokenizer resolved by NAME from Em3
//! (`models.<algo>.tokenizer`, `hylla_config::ModelEntry::tokenizer` — plain
//! backticks, NOT an intra-doc link: `hylla-config` is deliberately NOT a
//! `hylla-llm` dependency, so the guard primitive stays config-agnostic). It is
//! the ONE place a concrete BPE is referenced, keeping the guard primitive
//! tokenizer-agnostic.
//!
//! Layering contract: pre-flight counting is the CHEAP optimization, not the
//! guarantee — the provider bisect in `guard_embed` remains ground truth. A
//! counter that MISMATCHES the provider's own tokenizer therefore only costs a
//! doomed round-trip (the provider still rejects and the bisect isolates the
//! offender); it never silently truncates. So an approximate-but-close counter
//! is safe; a WRONG one (unknown name) is not, and is refused up front.
//!
//! Scope: `cl100k_base` ONLY (text-embedding-3-*, ada-002 — the encodings Hylla
//! embeds today). Referencing only `cl100k_base_singleton` keeps the o200k vocab
//! asset linker-stripped: cl100k costs ≈ +1.7MiB, and naming o200k as well adds
//! ≈ +3.6MiB more. `o200k_base` is DEFERRED until a consumer exists; requesting it — or
//! any unknown name — is a fail-loud [`LlmError::UnknownTokenizer`], never a
//! silent fallback to a wrong tokenizer.

use std::sync::OnceLock;

use tiktoken_rs::{CoreBPE, cl100k_base_singleton};

use crate::traits::LlmError;

/// The cl100k vocabulary, once built. Kept here, not only in tiktoken, so a
/// test can see whether it is built yet.
static CL100K: OnceLock<&'static CoreBPE> = OnceLock::new();

/// The cl100k vocabulary, built on the first call. Building it costs far more
/// than the rest of a `hylla serve` start, so only a count pays for it.
fn cl100k() -> &'static CoreBPE {
    CL100K.get_or_init(cl100k_base_singleton)
}

/// Canonical name of the only wired tokenizer (the Em3 `tokenizer` config value
/// that resolves). Kept as a const so the resolver, docstrings, and error text
/// agree on one spelling.
pub const CL100K_BASE: &str = "cl100k_base";

/// A real, per-model token counter over a bundled tiktoken vocabulary.
///
/// Constructed by NAME ([`TokenCounter::resolve`]) so the Em3 `tokenizer` key
/// selects it; injected into [`crate::guard::guard_embed`] as the pre-flight
/// `count_tokens` closure (`|s| counter.count(s)`). `Copy` (it holds only a
/// static name; the vocabulary is a process-wide singleton built on the first
/// count) so the closure can capture it freely.
#[derive(Clone, Copy)]
pub struct TokenCounter {
    /// The resolved tokenizer name, echoed back for provenance/diagnostics.
    name: &'static str,
}

impl std::fmt::Debug for TokenCounter {
    /// `CoreBPE` carries megabytes of vocab and no useful `Debug`; print only the
    /// tokenizer name so a `TokenCounter` in an error/log stays small + readable.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("TokenCounter")
            .field("name", &self.name)
            .finish()
    }
}

impl TokenCounter {
    /// Resolve a per-model tokenizer NAME to a real counter, fail-loud.
    ///
    /// Only [`CL100K_BASE`] is wired; every other name (including the deferred
    /// `"o200k_base"`) is an [`LlmError::UnknownTokenizer`] — never a silent
    /// fallback, because counting with the wrong BPE is the silent-cap class
    /// §1.1.22 forbids.
    ///
    /// # Errors
    /// [`LlmError::UnknownTokenizer`] when `tokenizer` is not a wired encoding.
    pub fn resolve(tokenizer: &str) -> Result<Self, LlmError> {
        match tokenizer {
            CL100K_BASE => Ok(Self { name: CL100K_BASE }),
            other => Err(LlmError::UnknownTokenizer {
                name: other.to_owned(),
            }),
        }
    }

    /// Token count for `text` via `encode_ordinary` — no special tokens, which
    /// matches OpenAI embedding INPUT accounting (special-token markers are not
    /// part of an embedding request's counted input).
    #[must_use]
    pub fn count(&self, text: &str) -> usize {
        cl100k().encode_ordinary(text).len()
    }

    /// The resolved tokenizer name (for the fallback-event `model`/provenance).
    #[must_use]
    pub fn tokenizer_name(&self) -> &'static str {
        self.name
    }

    /// Whether this process has built the vocabulary yet. Test-only: the
    /// `test-doubles` feature keeps it out of the production API.
    #[cfg(feature = "test-doubles")]
    #[must_use]
    pub fn vocabulary_loaded() -> bool {
        CL100K.get().is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cl100k_resolves_and_counts_real_bpe_tokens_not_chars() {
        let c = TokenCounter::resolve(CL100K_BASE).expect("cl100k is wired");
        assert_eq!(c.tokenizer_name(), CL100K_BASE);
        // Empty = zero tokens (guard's pre-flight must treat "" as always ≤ cap).
        assert_eq!(c.count(""), 0);
        // A word that BPE-splits into >1 token proves this is real subword
        // tokenization, not a char/byte count: "tokenization" is one 12-char
        // string but encodes to multiple cl100k tokens.
        let n = c.count("tokenization");
        assert!(n >= 2, "expected multi-token BPE split, got {n}");
        assert!(n < "tokenization".len(), "tokens must be fewer than chars");
        // Monotonic under concatenation — longer input never counts fewer tokens.
        assert!(c.count("tokenization tokenization") > n);
    }

    /// Reference encodings published in OpenAI's cookbook notebook
    /// `examples/How_to_count_tokens_with_tiktoken.ipynb` (`compare_encodings`
    /// output, `cl100k_base` rows): a long word, a code-like expression with
    /// whitespace, and multi-byte non-Latin text. Token IDS are asserted, not only
    /// counts, so a different BPE that happens to agree on length still fails.
    #[test]
    fn cl100k_matches_published_tiktoken_reference_encodings() {
        let c = TokenCounter::resolve(CL100K_BASE).expect("cl100k is wired");
        let cases: [(&str, &[u32]); 3] = [
            (
                "antidisestablishmentarianism",
                &[519, 85342, 34500, 479, 8997, 2191],
            ),
            ("2 + 2 = 4", &[17, 489, 220, 17, 284, 220, 19]),
            (
                "お誕生日おめでとう",
                &[33334, 45918, 243, 21990, 9080, 33334, 62004, 16556, 78699],
            ),
        ];
        for (text, ids) in cases {
            assert_eq!(cl100k().encode_ordinary(text), ids, "{text}");
            assert_eq!(c.count(text), ids.len(), "{text}");
        }
    }

    /// The local count is the true cl100k count, and it is NOT what the provider's
    /// per-request cap measures: that figure is UTF-8 bytes / 4. On this prose the
    /// two diverge by the same ~17% FD-B3 measured, which is why the batch planner
    /// carries a separate byte bound instead of inflating this count.
    #[test]
    fn cl100k_count_of_prose_sits_below_the_providers_byte_estimate() {
        let c = TokenCounter::resolve(CL100K_BASE).expect("cl100k is wired");
        let prose = "Alterations of the architecture of cerebral white matter in the developing human brain can affect cortical development and result in functional disabilities.";
        let tokens = c.count(prose);
        let estimate = prose.len().div_ceil(4);
        assert!(estimate > tokens, "tokens={tokens} estimate={estimate}");
    }

    #[test]
    fn unknown_tokenizer_name_is_a_loud_typed_error() {
        let err = TokenCounter::resolve("bogus-encoding").unwrap_err();
        assert!(matches!(err, LlmError::UnknownTokenizer { name } if name == "bogus-encoding"));
    }

    #[test]
    fn o200k_is_deferred_and_fails_loud_rather_than_silently_wrong() {
        // Regression: o200k_base is a REAL tiktoken encoding but intentionally
        // NOT wired (size deferral). It must error like any unknown name, never
        // silently resolve to cl100k (which would mis-count GPT-5/o-series text).
        let err = TokenCounter::resolve("o200k_base").unwrap_err();
        assert!(matches!(err, LlmError::UnknownTokenizer { name } if name == "o200k_base"));
    }
}
