//! Ranking bias + token-budget cutting for search results.
//!
//! Two rankings biases, both SPEC-mandated:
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
//! [`apply_token_budget`] is the NO SILENT CAPS discipline
//! applied to result *content size* rather than row count: a caller handing
//! ranked hits to an LLM context window needs a hard character budget, and
//! cutting the list must report how many hits were elided rather than
//! silently shrinking the list.

use std::collections::HashMap;

use hylla_model::{NodeId, SearchHit, Snapshot};
use hylla_storage::Activation;

use crate::activation::decayed;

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

/// The resolved weighted-graph tuning parameters the [`blend`] pass consumes,
/// mirroring `hylla-config`'s `WeightsConfig` as PLAIN `f64`s.
///
/// Deliberately a local plain struct, NOT a `hylla_config::WeightsConfig`:
/// `hylla-search` is a leaf projection crate that does not (and should not)
/// depend on `hylla-config` — the caller (the MCP search leg) resolves the
/// config through the ONE cascade and hands the already-validated `.value`s
/// down. Every field's DOMAIN was checked at config-resolve time
/// (`weights.rs`), so [`blend`] treats them as trusted (`decayed`'s
/// `debug_assert` preconditions), never re-validating — a violation would be a
/// build/config bug, not runtime data. Holds ZERO in-code constants (§14.4
/// "no universal constants"): every value originates from `WeightsConfig`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlendWeights {
    /// Blend weight of the veracity factor `g` ∈ `[0,1]` (`weights.veracity_weight`).
    pub veracity_weight: f64,
    /// Blend weight of the activation factor `r` ∈ `[0,1]` (`weights.activation_weight`).
    pub activation_weight: f64,
    /// UCB exploration coefficient `c` ≥ 0 (`weights.ucb_c`).
    pub ucb_c: f64,
    /// Activation decay half-life in SNAPSHOTS (bands), > 0
    /// (`weights.decay_half_life_snapshots`); passed verbatim to [`decayed`].
    pub decay_half_life_snapshots: f64,
    /// Activation decay floor ∈ `[0,1]` (`weights.decay_floor`); passed
    /// verbatim to [`decayed`].
    pub decay_floor: f64,
}

/// Veracity blend factor `g` for one hit.
///
/// `None` (no external fact asserted) → neutral `1.0`: the blend NEVER
/// penalizes an unasserted node (OQ1/DL-10). Otherwise
/// `g = (1 - w) + w·veracity`: at `w = 1` veracity fully gates the score (a
/// retracted paper, `veracity = 0`, collapses `g` to `0` → suppressed, the
/// §14.4 acceptance); at `w = 0` veracity is ignored (`g ≡ 1`). Monotone
/// increasing in `veracity`, so a lower veracity never OUT-ranks a higher one.
fn veracity_factor(veracity: Option<f32>, weight: f64) -> f64 {
    match veracity {
        None => 1.0,
        Some(v) => (1.0 - weight) + weight * v as f64,
    }
}

/// Activation blend factor `r` for one hit from its already-`decayed`
/// multiplier.
///
/// `r = (1 - w) + w·decayed`: at `w = 0` usage is ignored (`r ≡ 1`); at
/// `w = 1` the full `decayed` multiplier (∈ `[floor, 1]`) applies, so a hot
/// node keeps its score while a cold/idle node is damped toward `w·floor` —
/// bounded below by construction (`decayed` is floored), never `0`, so usage
/// alone can never permanently bury a node (UCB re-lifts it).
fn activation_factor(decayed_r: f64, weight: f64) -> f64 {
    (1.0 - weight) + weight * decayed_r
}

/// Additive UCB1 exploration bonus for one hit (anti rich-get-richer).
///
/// `c · sqrt(ln(N) / n)` with Laplace smoothing `n = usage_count + 1`,
/// `N = total_retrievals + 1`, so a NEVER-served node (`usage_count = 0`) gets
/// the LARGEST FINITE bonus rather than a div-by-zero `+∞`, and `ln(N) ≥ 0`
/// always (`N ≥ 1`). Strictly DECREASING in `usage_count` → a cold node
/// outbids an otherwise-equally-scored heavily-served one. `total_retrievals`
/// is the summed pull count over the candidate set (see [`blend`]); when it is
/// `0` (a corpus with no usage yet) `ln(1) = 0` zeroes every bonus — there is
/// nothing to explore relative to, and ranking falls back to `g · score · r`.
/// [`blend`], not this function, applies the veracity gate to the result.
fn ucb_bonus(usage_count: u64, total_retrievals: u64, c: f64) -> f64 {
    let n = (usage_count + 1) as f64;
    let big_n = (total_retrievals + 1) as f64;
    c * (big_n.ln() / n).sqrt()
}

/// The weighted-graph rerank: reweights each already-ranked hit by
/// `final = g(veracity) · (score · r(activation) + UCB_bonus)`, overwriting
/// `hit.score` with the blended value and stable-sorting descending.
///
/// `g` gates the WHOLE sum, exploration included. An additive bonus left
/// OUTSIDE `g` would hand a retracted node (`veracity 0`, never served, hence
/// the largest finite [`ucb_bonus`]) the top exploration bid, so retraction
/// would PROMOTE withdrawn content — the inverse of §14.4's suppression
/// acceptance.
///
/// Runs AFTER [`rerank`]'s keyword biases (it consumes their adjusted
/// `hit.score` as the base relevance) and is the LAST ranking stage before a
/// page is served. `now` is the recency reference the activation decay
/// measures distance FROM — the MCP leg passes the read's resolved pin
/// snapshot, so recency is judged consistently with the temporal read.
///
/// Signal sourcing (zero fabricated data):
/// - `veracity` rides on each [`SearchHit`] (projected straight from the
///   `nodes.veracity` column by the FTS adapter — no per-hit node refetch).
/// - `activations` is the batch [`Activation`] map for exactly these hit ids;
///   an id ABSENT from it is "never served" → treated as `usage_count = 0`
///   (so `decayed` returns the floor and the UCB bonus is maximal), NEVER a
///   fabricated zero-recency row.
/// - `total_retrievals` = Σ `usage_count` over the provided activations — a
///   local, honest pull count. MVP keeps NO persisted global counter (that
///   side-table is YAGNI until an eval needs it); this local sum is sufficient
///   for the relative exploration ordering UCB provides.
///
/// **Node-level `confidence` is deliberately OMITTED (OQ3).** `confidence` is
/// an EDGE-only provenance-trust weight (`hylla_model::edge.rs`); a
/// [`SearchHit`] is a NODE projection with no single confidence to blend, so
/// the multiplicative blend is `veracity · activation` (+ UCB) only — the
/// `h(trust)` factor of the full §14.4 formula stays edge-scoped and out of
/// the node-rank blend until edge-aware rerank lands (TrustRank = EG1-deferred).
pub fn blend(
    mut hits: Vec<SearchHit>,
    activations: &HashMap<NodeId, Activation>,
    weights: &BlendWeights,
    now: Snapshot,
) -> Vec<SearchHit> {
    let total_retrievals: u64 = activations.values().map(|a| a.usage_count).sum();

    for hit in &mut hits {
        let g = veracity_factor(hit.veracity, weights.veracity_weight);
        // Absent id = never served: usage_count 0 forces decayed → floor
        // regardless of `last_used`, so `now` is a safe distance-0 stand-in.
        let (usage_count, last_used) = match activations.get(&hit.id) {
            Some(a) => (a.usage_count, a.last_used_snapshot),
            None => (0, now),
        };
        let r = activation_factor(
            decayed(
                usage_count,
                last_used,
                now,
                weights.decay_half_life_snapshots,
                weights.decay_floor,
            ) as f64,
            weights.activation_weight,
        );
        let ucb = ucb_bonus(usage_count, total_retrievals, weights.ucb_c);
        hit.score = ((hit.score as f64 * r + ucb) * g) as f32;
    }

    hits.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits
}

/// A list cut to fit a budget, with the mandated explicit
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
            matched_facet: None,
            approximate: None,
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

    // ---- Wt4 weighted blend ----

    use std::collections::HashMap;

    use hylla_model::Snapshot;
    use hylla_storage::Activation;

    /// Default-parity weights: matches `WEIGHTS_DEFAULTS_TOML` so the blend
    /// tests exercise the shipped values, not invented ones.
    const W: BlendWeights = BlendWeights {
        veracity_weight: 1.0,
        activation_weight: 0.5,
        ucb_c: std::f64::consts::SQRT_2,
        decay_half_life_snapshots: 30.0,
        decay_floor: 0.1,
    };

    fn hit_v(name: &str, score: f32, veracity: Option<f32>) -> SearchHit {
        let mut h = hit(name, "code.Function", score);
        h.veracity = veracity;
        h
    }

    #[test]
    fn veracity_factor_none_is_neutral_never_penalized() {
        // None = no external fact → 1.0 at every weight (OQ1/DL-10).
        assert_eq!(veracity_factor(None, 1.0), 1.0);
        assert_eq!(veracity_factor(None, 0.5), 1.0);
        assert_eq!(veracity_factor(None, 0.0), 1.0);
    }

    #[test]
    fn veracity_factor_full_weight_gates_retraction_to_zero() {
        assert_eq!(veracity_factor(Some(0.0), 1.0), 0.0); // retracted → suppressed
        assert_eq!(veracity_factor(Some(1.0), 1.0), 1.0); // fully veracious → untouched
        assert_eq!(veracity_factor(Some(0.5), 1.0), 0.5); // concern → half
    }

    #[test]
    fn veracity_factor_zero_weight_ignores_veracity() {
        // w = 0 ⇒ g ≡ 1 regardless of veracity.
        assert_eq!(veracity_factor(Some(0.0), 0.0), 1.0);
        assert_eq!(veracity_factor(Some(0.3), 0.0), 1.0);
    }

    #[test]
    fn activation_factor_bounds_are_ignore_at_zero_passthrough_at_one() {
        assert_eq!(activation_factor(0.42, 0.0), 1.0); // usage ignored
        assert_eq!(activation_factor(0.42, 1.0), 0.42); // full passthrough
    }

    #[test]
    fn ucb_bonus_is_monotone_decreasing_in_usage_cold_node_bids_highest() {
        let n = 100; // some total pulls so ln(N) > 0
        let cold = ucb_bonus(0, n, W.ucb_c);
        let warm = ucb_bonus(5, n, W.ucb_c);
        let hot = ucb_bonus(50, n, W.ucb_c);
        assert!(
            cold > warm && warm > hot,
            "cold {cold} warm {warm} hot {hot}"
        );
        assert!(
            cold > 0.0,
            "a never-served node gets a positive exploration bonus"
        );
    }

    #[test]
    fn ucb_bonus_is_zero_when_no_pulls_recorded_yet() {
        // total_retrievals 0 ⇒ ln(1) = 0 ⇒ no exploration signal for anyone.
        assert_eq!(ucb_bonus(0, 0, W.ucb_c), 0.0);
    }

    #[test]
    fn blend_drops_a_retracted_hit_below_an_equal_scored_clean_hit() {
        // Equal base relevance; the ONLY difference is veracity.
        let retracted = hit_v("retracted", 5.0, Some(0.0));
        let clean = hit_v("clean", 5.0, None);
        let ranked = blend(
            vec![retracted, clean],
            &HashMap::new(),
            &W,
            Snapshot::committed(1).unwrap(),
        );
        assert_eq!(
            ranked[0].name.as_str(),
            "clean",
            "veracity 0 must suppress the retracted hit under the equal clean one"
        );
    }

    #[test]
    fn blend_none_veracity_ranks_by_raw_score_never_perturbed_by_veracity() {
        // Two unasserted (None) hits: g ≡ 1 for both, so ordering follows raw
        // score — veracity introduces no penalty/boost when absent.
        let hi = hit_v("hi", 9.0, None);
        let lo = hit_v("lo", 1.0, None);
        let ranked = blend(
            vec![lo, hi],
            &HashMap::new(),
            &W,
            Snapshot::committed(1).unwrap(),
        );
        assert_eq!(ranked[0].name.as_str(), "hi");
        assert_eq!(ranked[1].name.as_str(), "lo");
    }

    #[test]
    fn blend_ucb_lifts_a_cold_node_over_an_equal_scored_heavily_served_one() {
        // Isolate exploration: activation_weight 0 (r ≡ 1) so only the UCB
        // term differentiates two equal-score, equal-veracity hits.
        let weights = BlendWeights {
            activation_weight: 0.0,
            ..W
        };
        let cold = hit_v("cold", 5.0, None);
        let hot = hit_v("hot", 5.0, None);
        let mut acts = HashMap::new();
        acts.insert(
            hot.id.clone(),
            Activation {
                usage_count: 500,
                last_used_snapshot: Snapshot::committed(1).unwrap(),
            },
        );
        let ranked = blend(
            vec![hot, cold],
            &acts,
            &weights,
            Snapshot::committed(1).unwrap(),
        );
        assert_eq!(
            ranked[0].name.as_str(),
            "cold",
            "the never-served node's exploration bonus must lift it over the heavily-served one"
        );
    }

    #[test]
    fn blend_never_lets_exploration_lift_a_retracted_hit_over_a_live_one() {
        // The inversion this gate exists to stop: a retracted node is by
        // definition never-served, so it draws the LARGEST finite UCB bid,
        // while a heavily-served live hit of low relevance draws the smallest.
        let retracted = hit_v("retracted", 5.0, Some(0.0));
        let live = hit_v("live", 0.5, None);
        let mut acts = HashMap::new();
        acts.insert(
            live.id.clone(),
            Activation {
                usage_count: 500,
                last_used_snapshot: Snapshot::committed(1).unwrap(),
            },
        );
        let ranked = blend(
            vec![retracted.clone(), live.clone()],
            &acts,
            &W,
            Snapshot::committed(1).unwrap(),
        );
        assert_eq!(
            ranked[0].name.as_str(),
            "live",
            "the exploration bonus must not survive the veracity gate"
        );
        assert_eq!(ranked[1].name.as_str(), "retracted");
        assert!(
            ranked[1].score < ranked[0].score,
            "retracted {} must score strictly under live {}",
            ranked[1].score,
            ranked[0].score
        );
    }

    #[test]
    fn blend_partial_veracity_weight_leaves_a_retracted_hit_its_declared_share() {
        // An operator declaring w < 1 declares how much veracity weighs; the
        // gate must not compile that choice away.
        let weights = BlendWeights {
            veracity_weight: 0.25,
            activation_weight: 0.0,
            ..W
        };
        let retracted = hit_v("retracted", 4.0, Some(0.0));
        let ranked = blend(
            vec![retracted],
            &HashMap::new(),
            &weights,
            Snapshot::committed(1).unwrap(),
        );
        assert_eq!(
            ranked[0].score, 3.0,
            "(1 - 0.25) of the 4.0 base relevance must survive the declared weight"
        );
    }

    #[test]
    fn blend_activation_multiplier_never_reaches_zero_floor_holds() {
        // A cold, unasserted hit's blended score stays strictly positive: the
        // activation floor keeps r ≥ (1-w)+w·floor > 0, so no node is buried.
        let cold = hit_v("cold", 4.0, None);
        let ranked = blend(
            vec![cold],
            &HashMap::new(),
            &W,
            Snapshot::committed(10_000).unwrap(),
        );
        assert!(
            ranked[0].score > 0.0,
            "floored activation must keep the score above zero, got {}",
            ranked[0].score
        );
    }
}
