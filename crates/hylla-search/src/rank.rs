//! Ranking bias + token-budget cutting for search results.
//!
//! Two rankings biases, both SPEC-mandated (`docs/MVP_BUILD_PLAN.md` U4.1):
//!
//! - **Qualified-identifier tokenization**: a query like `pkg.Foo` or
//!   `pkg::Foo` names the identifier `Foo`, qualified by a package/module
//!   path. [`tokenize_qualified`] splits on the punctuation a caller would
//!   use to write such a reference (`.`, `::`, `/`) so the FTS query text
//!   used against the raw `name` index is the identifier itself, and
//!   [`rerank`] boosts a hit whose `name` matches that last segment (an
//!   actual usage/definition site) above a hit that merely contains the
//!   query as an unrelated substring.
//! - **Behavior-over-data-carrier bias**: a function/method (behavior) is
//!   usually what a code-understanding query is actually after, ahead of a
//!   struct/type/field of the same or lower relevance (a data carrier) —
//!   [`rerank`] adds a small tie-breaking bonus for behavior-shaped `kind`s.
//!
//! [`apply_token_budget`] is the SPEC §1.1.22 NO SILENT CAPS discipline
//! applied to result *content size* rather than row count: a caller handing
//! ranked hits to an LLM context window needs a hard character budget, and
//! cutting the list must report how many hits were elided rather than
//! silently shrinking the list.

use hylla_model::SearchHit;

/// Tie-breaking bonus for a hit whose `name` exactly matches the full query
/// text (case-insensitive) — the strongest possible signal a naive substring
/// match cannot express.
const EXACT_MATCH_BONUS: f32 = 100.0;

/// Tie-breaking bonus for a hit whose `name` exactly matches the last
/// segment of a qualified-identifier query (e.g. `Foo` in `pkg.Foo`).
const QUALIFIED_SEGMENT_MATCH_BONUS: f32 = 50.0;

/// Small tie-breaking bonus for a behavior-shaped `kind` (function/method)
/// over a data-carrier `kind` (struct/type/field/...) of otherwise-equal
/// relevance.
const BEHAVIOR_KIND_BONUS: f32 = 1.0;

/// Splits a query string into the segments a qualified identifier reference
/// would be written with (`.`, `::`, `/` as separators), dropping empty
/// segments (e.g. a leading `/` or a doubled separator never produces a
/// spurious empty token).
///
/// A query with no such punctuation returns one segment: the whole query
/// text.
pub fn tokenize_qualified(query: &str) -> Vec<&str> {
    query
        .split("::")
        .flat_map(|piece| piece.split(['.', '/']))
        .filter(|segment| !segment.is_empty())
        .collect()
}

/// True for a `kind` that names behavior (a function or method) rather than
/// a data carrier (struct/type/field/etc.) — the signal
/// [`rerank`]'s behavior-over-data-carrier bias keys on.
///
/// Suffix-matched (`code.Function`, `doc.Method`, ...) rather than an exact
/// allow-list so this stays correct as `hylla-ingest` lands more per-kind
/// prefixes without this crate needing to track every one.
fn is_behavior_kind(kind: &str) -> bool {
    kind.ends_with("Function") || kind.ends_with("Method")
}

/// Reorders `hits` (already scored by the storage adapter's own relevance
/// metric, e.g. bm25) applying the qualified-identifier and
/// behavior-over-data-carrier biases documented on this module, then
/// stable-sorts descending by the adjusted score.
///
/// `query` is the caller's ORIGINAL query text (not the possibly-narrowed
/// text actually sent to the storage adapter — see
/// [`crate::keyword::search`]), so the exact-match/qualified-segment bonuses
/// are judged against what the caller actually asked for.
pub fn rerank(mut hits: Vec<SearchHit>, query: &str) -> Vec<SearchHit> {
    let segments = tokenize_qualified(query);
    let last_segment = segments.last().copied();

    for hit in &mut hits {
        let mut bonus = 0.0f32;
        if hit.name.eq_ignore_ascii_case(query) {
            bonus += EXACT_MATCH_BONUS;
        } else if let Some(segment) = last_segment
            && hit.name.eq_ignore_ascii_case(segment)
        {
            bonus += QUALIFIED_SEGMENT_MATCH_BONUS;
        }
        if is_behavior_kind(&hit.kind) {
            bonus += BEHAVIOR_KIND_BONUS;
        }
        hit.score += bonus;
    }

    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits
}

/// A list cut to fit a budget, with the SPEC §1.1.22-mandated explicit
/// elision count — never a bare shorter `Vec<T>` that looks complete either
/// way (mirrors [`hylla_model::Page`]'s `truncated` discipline, but for a
/// character budget rather than a row-count limit).
#[derive(Debug, Clone, PartialEq)]
pub struct Budgeted<T> {
    /// The items that fit within the budget, in input order.
    pub items: Vec<T>,
    /// How many trailing items were cut to stay within the budget. `0` means
    /// nothing was elided.
    pub elided: usize,
}

/// Cuts `hits` (assumed already ranked, most-relevant first — typically the
/// output of [`rerank`]) to fit within `budget_chars`, an approximate
/// character budget over each hit's `name` + `kind` text.
///
/// Cuts at the first hit that would overflow the budget rather than
/// skipping-and-continuing past it: `hits` is a ranked list, so preserving
/// "if truncated, the highest-ranked prefix survives" is the useful
/// contract, not "however many happen to fit under any ordering."
pub fn apply_token_budget(hits: Vec<SearchHit>, budget_chars: usize) -> Budgeted<SearchHit> {
    let mut used = 0usize;
    let mut cut_at = hits.len();
    for (index, hit) in hits.iter().enumerate() {
        let cost = hit.name.len() + hit.kind.len();
        if used + cost > budget_chars {
            cut_at = index;
            break;
        }
        used += cost;
    }

    let elided = hits.len() - cut_at;
    let mut items = hits;
    items.truncate(cut_at);
    Budgeted { items, elided }
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeIdBuilder};
    use pretty_assertions::assert_eq;

    use super::*;

    fn hit(name: &str, kind: &str, score: f32) -> SearchHit {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let id = NodeIdBuilder::new(&artifact).segment(name).build();
        SearchHit {
            id,
            kind: kind.into(),
            name: name.into(),
            language: None,
            score,
            veracity: None,
        }
    }

    #[test]
    fn tokenize_qualified_splits_on_dot_colon_colon_and_slash() {
        assert_eq!(tokenize_qualified("pkg.Foo"), vec!["pkg", "Foo"]);
        assert_eq!(tokenize_qualified("pkg::Foo"), vec!["pkg", "Foo"]);
        assert_eq!(
            tokenize_qualified("github.com/me/foo"),
            vec!["github", "com", "me", "foo"]
        );
    }

    #[test]
    fn tokenize_qualified_with_no_punctuation_returns_one_segment() {
        assert_eq!(tokenize_qualified("Foo"), vec!["Foo"]);
    }

    #[test]
    fn tokenize_qualified_drops_empty_segments() {
        assert_eq!(tokenize_qualified("/pkg//Foo"), vec!["pkg", "Foo"]);
    }

    #[test]
    fn rerank_ranks_qualified_segment_exact_match_above_unrelated_substring_hit() {
        // "FooExtraNoise" merely contains "Foo" as a substring and starts
        // with a slightly higher raw bm25-style score; "Foo" itself is the
        // real identifier `pkg.Foo` names.
        let decoy = hit("FooExtraNoise", "code.Function", 5.0);
        let target = hit("Foo", "code.Function", 4.0);
        let ranked = rerank(vec![decoy.clone(), target.clone()], "pkg.Foo");
        assert_eq!(ranked[0].name.as_str(), "Foo");
        assert_eq!(ranked[1].name.as_str(), "FooExtraNoise");
    }

    #[test]
    fn rerank_prefers_behavior_kind_over_data_carrier_kind_at_equal_relevance() {
        let function_hit = hit("Widget", "code.Function", 3.0);
        let struct_hit = hit("Widget", "code.Struct", 3.0);
        let ranked = rerank(vec![struct_hit, function_hit], "Widget");
        assert_eq!(ranked[0].kind.as_str(), "code.Function");
        assert_eq!(ranked[1].kind.as_str(), "code.Struct");
    }

    #[test]
    fn rerank_boosts_full_exact_match_above_a_higher_scored_partial_hit() {
        let partial = hit("HandleRequestExtra", "code.Function", 10.0);
        let exact = hit("HandleRequest", "code.Function", 1.0);
        let ranked = rerank(vec![partial, exact], "HandleRequest");
        assert_eq!(ranked[0].name.as_str(), "HandleRequest");
    }

    #[test]
    fn apply_token_budget_reports_zero_elided_when_everything_fits() {
        let hits = vec![
            hit("a", "code.Function", 1.0),
            hit("b", "code.Function", 1.0),
        ];
        let budgeted = apply_token_budget(hits.clone(), 1_000);
        assert_eq!(budgeted.items, hits);
        assert_eq!(budgeted.elided, 0);
    }

    #[test]
    fn apply_token_budget_cuts_and_reports_elided_count_never_silently() {
        let hits = vec![
            hit("first", "code.Function", 3.0),
            hit("second", "code.Function", 2.0),
            hit("third", "code.Function", 1.0),
        ];
        // "first" costs len("first")+len("code.Function") = 5+13 = 18.
        let budgeted = apply_token_budget(hits, 18);
        assert_eq!(budgeted.items.len(), 1);
        assert_eq!(budgeted.items[0].name.as_str(), "first");
        assert_eq!(budgeted.elided, 2);
    }

    #[test]
    fn apply_token_budget_of_zero_elides_everything() {
        let hits = vec![hit("a", "code.Function", 1.0)];
        let budgeted = apply_token_budget(hits, 0);
        assert!(budgeted.items.is_empty());
        assert_eq!(budgeted.elided, 1);
    }
}
