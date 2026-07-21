//! Deterministic prose-splitting cascade (SPEC §6.10; embedding-cap variant
//! DL-41) — the pure boundary logic the node-split op (Em2) is built on.
//!
//! Why here: the structural-phase content-embedding `split` fallback
//! (§6.3.2, hylla-ingest) consumes this rule TODAY; the enrichment-phase
//! summary fallback is the SECOND planned consumer of the SAME rule. hylla-doc
//! sits below ingest in the dep graph (ingest already depends on it), so the
//! rule lives here once rather than forking. NOTE: hylla-enrich does NOT
//! depend on hylla-doc yet — the enrichment consumer must add that dep when it
//! lands; this placement is what lets it without a cycle.
//!
//! What this is / is NOT: [`split_prose`] is the PURE, total boundary
//! function — text + `effective_limit` (tokens) → semantic fragments OR a
//! terminal exhaustion signal. It does NOT build the split `ChangeSet`
//! (close original window, mint sibling nodes, `split_from` provenance,
//! re-embed) — that transformation + its `split_exhausted` persistence are a
//! follow-on unit needing a `hylla-model` provenance home (§6.10 "one
//! shape"). This primitive supplies the fragment content those siblings
//! carry, nothing more.
//!
//! PROSE-TIER ONLY (§6.10): boundaries are sentence → clause. Code nodes are
//! NEVER split mid-syntax — the caller gates by node kind (over-cap code
//! summaries → `resummarize`, code `content` → `reject`, per the §6.3.2
//! matrix); this module is never handed code content.
//!
//! Token counting is INJECTED (`Fn(&str) -> usize`), mirroring the Em1 guard:
//! the per-model tokenizer wires in via config (Em3), so this crate takes no
//! tokenizer dependency and BPE (non-additive) counts stay authoritative —
//! every candidate fragment is measured on its FULL concatenated text, never
//! by summing part counts.
//!
//! Losslessness (§1.1.22 NO SILENT CAPS): fragments PARTITION the input —
//! their concatenation is byte-identical to `text`. Splitting never drops,
//! truncates, or rewrites a character; on exhaustion the original is KEPT
//! INTACT and only flagged.

/// Sentence terminators (`.`/`?`/`!`) — a boundary is one of these followed by
/// whitespace, matching SPEC §6.10 tier-1 (`. ` / `? ` / `! `).
const SENTENCE_TERMS: [char; 3] = ['.', '?', '!'];

/// Clause terminators (`,`/`;`) — SPEC §6.10 tier-2 (`, ` / `; `), attempted
/// only on fragments a sentence split left over `limit`.
const CLAUSE_TERMS: [char; 2] = [',', ';'];

/// Outcome of the §6.10 prose-splitting cascade over one node's text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProseSplit {
    /// Text already within `effective_limit` — no split needed (the caller
    /// embeds it as-is; this is not a defect, it is the common case).
    Fits,
    /// Text split into ≥2 semantic fragments, EACH `≤ effective_limit`
    /// (oracle §6.10). Fragments are in source order and partition the input
    /// (concatenation == original), so the caller mints them as ordered
    /// siblings carrying `split_from` + index provenance.
    Fragments(Vec<String>),
    /// Even clause-boundary splitting leaves an indivisible piece over
    /// `effective_limit` (e.g. one boundary-less run). Per §6.10 the original
    /// is KEPT INTACT; the caller sets the terminal `split_exhausted` flag +
    /// records `token_count` (the §6.10 `split_token_count`). Terminal — no
    /// loop, no new kind.
    Exhausted {
        /// Measured token count of the (intact) original — §6.10
        /// `split_token_count`, for the queryable terminal flag.
        token_count: usize,
    },
}

/// Splits `text` into semantic fragments each within `effective_limit` tokens,
/// or reports terminal exhaustion (SPEC §6.10 cascade; DL-41 embedding-cap
/// variant).
///
/// Cascade: (1) if it fits → [`ProseSplit::Fits`]; (2) greedily pack SENTENCE
/// segments into fragments ≤ limit; (3) for any packed fragment still over
/// limit, re-pack its CLAUSE segments; (4) if every resulting fragment is
/// within limit AND there are ≥2 → [`ProseSplit::Fragments`]; else the input
/// has an indivisible over-limit run → [`ProseSplit::Exhausted`] (original
/// kept intact).
///
/// `effective_limit` is `min(per-kind budget, embedding effective_cap)` per
/// §6.10 — computed by the caller (it owns both the kind budget and the Em1
/// [`crate`]-external guard cap); this function only enforces it.
///
/// Pure + total + deterministic: identical `(text, effective_limit, counter)`
/// always yields identical output — the idempotent-re-split property the
/// atomic `ChangeSet` transformation rests on.
pub fn split_prose(
    text: &str,
    effective_limit: usize,
    count_tokens: impl Fn(&str) -> usize,
) -> ProseSplit {
    if count_tokens(text) <= effective_limit {
        return ProseSplit::Fits;
    }

    // Tier 1: pack sentences.
    let packed = pack(
        segment(text, &SENTENCE_TERMS),
        effective_limit,
        &count_tokens,
    );

    // Tier 2: any still-oversized fragment gets a clause-boundary re-pack;
    // an indivisible over-limit piece flips `exhausted` (original kept intact).
    let mut out: Vec<String> = Vec::with_capacity(packed.len());
    let mut exhausted = false;
    for frag in packed {
        if count_tokens(&frag) <= effective_limit {
            out.push(frag);
            continue;
        }
        for sub in pack(
            segment(&frag, &CLAUSE_TERMS),
            effective_limit,
            &count_tokens,
        ) {
            if count_tokens(&sub) > effective_limit {
                exhausted = true;
            }
            out.push(sub);
        }
    }

    // `out.len() < 2` means no real division happened (a single indivisible
    // run) — treat as exhaustion, not a spurious one-fragment "split".
    if exhausted || out.len() < 2 {
        ProseSplit::Exhausted {
            token_count: count_tokens(text),
        }
    } else {
        ProseSplit::Fragments(out)
    }
}

/// Cuts `text` into consecutive slices AFTER each boundary — a terminator in
/// `terms` immediately followed by whitespace — consuming the whole trailing
/// whitespace run so the next slice starts at a word. Slices partition `text`
/// (concatenation == input); a boundary-less `text` yields one slice.
fn segment(text: &str, terms: &[char]) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut it = text.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if !terms.contains(&c) {
            continue;
        }
        // A terminator is only a boundary when whitespace follows.
        if !matches!(it.peek(), Some(&(_, nc)) if nc.is_whitespace()) {
            continue;
        }
        let mut end = i + c.len_utf8();
        while let Some(&(j, nc)) = it.peek() {
            if nc.is_whitespace() {
                end = j + nc.len_utf8();
                it.next();
            } else {
                break;
            }
        }
        out.push(text[start..end].to_string());
        start = end;
    }
    if start < text.len() {
        out.push(text[start..].to_string());
    }
    out
}

/// Greedily packs `units` (segments, in order) into fragments: a unit joins
/// the current fragment unless doing so would push its FULL concatenated token
/// count over `limit`, in which case it starts the next fragment. A lone unit
/// already over `limit` is emitted on its own (the caller's cascade decides
/// whether to sub-split or flag it). Rejoin is bare concatenation, so
/// fragments stay a partition of the original text (§1.1.22 losslessness).
///
/// Perf: re-counts the full growing candidate per unit → O(n²) BPE encodes for
/// many-unit nodes; negligible at the 500–1000-char prose tier, but bound or
/// memoize the running count if the DL-41 extension splits page-scale nodes
/// near an 8192 cap.
fn pack(units: Vec<String>, limit: usize, count_tokens: &impl Fn(&str) -> usize) -> Vec<String> {
    let mut frags: Vec<String> = Vec::new();
    let mut cur = String::new();
    for unit in units {
        if !cur.is_empty() {
            let mut candidate = cur.clone();
            candidate.push_str(&unit);
            if count_tokens(&candidate) > limit {
                frags.push(std::mem::take(&mut cur));
            }
        }
        cur.push_str(&unit);
    }
    if !cur.is_empty() {
        frags.push(cur);
    }
    frags
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// Word-count stand-in for a tokenizer: deterministic, monotonic in
    /// length, boundary-agnostic — enough to exercise the cascade without
    /// pulling a BPE dep into this pure-logic test (the real per-model counter
    /// is injected at the call site).
    fn words(s: &str) -> usize {
        s.split_whitespace().count()
    }

    /// Concatenating the fragments must reproduce the input byte-for-byte —
    /// the losslessness invariant every non-`Fits` outcome must uphold.
    fn assert_partition(text: &str, frags: &[String]) {
        assert_eq!(frags.concat(), text, "fragments must partition input");
    }

    #[test]
    fn within_limit_is_fits_no_split() {
        assert_eq!(split_prose("one two three.", 10, words), ProseSplit::Fits);
        // Empty text trivially fits (count 0).
        assert_eq!(split_prose("", 1, words), ProseSplit::Fits);
    }

    #[test]
    fn splits_on_sentence_boundaries_each_within_limit() {
        // 3 four-word sentences; limit 5 → each sentence its own fragment.
        let text = "aa bb cc dd. ee ff gg hh. ii jj kk ll.";
        let ProseSplit::Fragments(frags) = split_prose(text, 5, words) else {
            panic!("expected sentence split");
        };
        assert_eq!(frags.len(), 3);
        for f in &frags {
            assert!(words(f) <= 5, "fragment over limit: {f:?}");
        }
        assert_partition(text, &frags);
    }

    #[test]
    fn packs_multiple_sentences_up_to_limit() {
        // Four 2-word sentences, limit 5 → greedy pack pairs them (2 frags).
        let text = "aa bb. cc dd. ee ff. gg hh.";
        let ProseSplit::Fragments(frags) = split_prose(text, 5, words) else {
            panic!("expected packed split");
        };
        assert_eq!(frags.len(), 2);
        assert_partition(text, &frags);
    }

    #[test]
    fn falls_back_to_clause_boundaries_when_a_sentence_exceeds_limit() {
        // One long sentence, no sentence boundary, but clause commas; limit 4
        // → clause packing divides it, every fragment within limit.
        let text = "aa bb cc, dd ee ff, gg hh ii, jj kk ll.";
        let ProseSplit::Fragments(frags) = split_prose(text, 4, words) else {
            panic!("expected clause split");
        };
        assert!(frags.len() >= 2);
        for f in &frags {
            assert!(words(f) <= 4, "fragment over limit: {f:?}");
        }
        assert_partition(text, &frags);
    }

    #[test]
    fn indivisible_over_limit_run_is_exhausted_and_kept_intact() {
        // No sentence/clause boundary anywhere and over limit → terminal
        // exhaustion carrying the measured count; original NOT mutated here.
        let text = "aa bb cc dd ee ff";
        assert_eq!(
            split_prose(text, 3, words),
            ProseSplit::Exhausted { token_count: 6 }
        );
    }

    #[test]
    fn single_oversized_clause_after_split_is_exhausted() {
        // Sentence split isolates a clause with 5 boundary-less words while
        // limit is 4 → that piece can't divide → exhaustion for the whole node
        // (original kept intact per §6.10), not a partial fragment set.
        let text = "aa bb. cc dd ee ff gg.";
        assert_eq!(
            split_prose(text, 4, words),
            ProseSplit::Exhausted { token_count: 7 }
        );
    }

    #[test]
    fn boundary_requires_trailing_whitespace_not_bare_punctuation() {
        // Decimal `3.14` and `a,b` have punctuation WITHOUT following
        // whitespace → NOT boundaries; the run is indivisible → exhausted
        // rather than cut mid-token.
        let text = "3.14 is a,b c,d value pi";
        // 6 whitespace-words, no boundary (no `. ` / `, `), limit 3 → exhausted.
        assert_eq!(
            split_prose(text, 3, words),
            ProseSplit::Exhausted { token_count: 6 }
        );
    }

    #[test]
    fn deterministic_and_lossless_on_unicode() {
        // Multi-byte content must slice on char boundaries and round-trip.
        let text = "café ☕ bar. naïve π approx. zeta done.";
        let a = split_prose(text, 3, words);
        let b = split_prose(text, 3, words);
        assert_eq!(a, b, "must be deterministic");
        if let ProseSplit::Fragments(frags) = a {
            assert_partition(text, &frags);
        }
    }
}
