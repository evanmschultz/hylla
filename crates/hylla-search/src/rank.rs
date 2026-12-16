//! Ranking bias + token-budget cutting for search results.
//!
//! Two rankings biases, both SPEC-mandated:
//!
//! - **Qualified-identifier tokenization**: a query like `pkg.Foo` or
//!   `pkg::Foo` names the identifier `Foo`, qualified by a package/module
//!   path. [`tokenize_qualified`] splits on the punctuation a caller would
//!   use to write such a reference (`.`, `::`, `/`) so the FTS query text
//!   used against the raw `name` index is the identifier itself, and
//!   [`rerank`] puts a hit whose `name` matches that last segment (an
//!   actual usage/definition site) in a TIER above a hit that merely contains
//!   the query as an unrelated substring.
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
//!
//! # The ranking pipeline, in order
//!
//! Each stage is a separate function because the ORDER is the contract,
//! and a stage folded into its neighbour is a stage nobody
//! can test alone:
//!
//! 1. each leg retrieves at its own declared depth (`vector`, `keyword`);
//! 2. [`Normalized::from_cosine`] / [`Normalized::from_relevance`] express each
//!    leg on the shared `[0, base_scale]` range against a DECLARED bound —
//!    never a bound read off the returned page, which would make a hit's score
//!    depend on what else came back;
//! 3. [`fuse`] joins the normalised legs into one relevance number, the
//!    DECLARED-weight mean per node. A single-leg search skips it: its fused
//!    score is its own normalised score. [`crate::query`] is the path that fuses
//!    keyword, vector and graph legs in one call;
//! 4. [`blend`] applies veracity and activation MULTIPLICATIVELY to the fused
//!    score and sorts, tier first. **The rulings say "veracity AND trust"; the
//!    `h(trust)` factor is NOT here.** Node-level trust is deferred as
//!    `docs/DEFERRED.md` EG1 (TrustRank propagation, eval-gated), so a blend
//!    that silently omitted it would leave a ruling and the code disagreeing
//!    with nothing to read the gap off;
//! 5. [`explore`] is its own stage over the sorted list — never a term in the
//!    sum, because an unbounded exploration term eventually outgrows whatever
//!    bounded quantity it is added to, and an explored pick is REPORTED;
//! 6. [`truncate`] cuts to the caller's `k` LAST and reports the cut.

use std::collections::HashMap;

use hylla_model::weights::{
    BaseScale, DepthMultiple, NonNegativeWeight, PositiveWeight, UnitWeight,
};
use hylla_model::{MatchTier, NodeId, SearchHit, Snapshot, Veracity};
use hylla_storage::Activation;

use crate::activation::decayed;

/// Small tie-breaking bonus for a behavior-shaped `kind` (function/method)
/// over a data-carrier `kind` (struct/type/field/...) of otherwise-equal
/// relevance.
///
/// In the ADAPTER'S OWN relevance units, applied before the leg is expressed
/// on the shared base scale, so its weight relative to the base is invariant
/// under a declared [`BlendWeights::base_scale`].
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

/// Assigns each hit its [`MatchTier`], applies the
/// behavior-over-data-carrier bonus, then sorts by tier first and the
/// adapter's adjusted relevance within a tier.
///
/// `query` is the caller's ORIGINAL query text (not the possibly-narrowed
/// text actually sent to the storage adapter — see
/// [`crate::keyword::search`]), so a tier is judged against what the caller
/// actually asked for.
///
/// The tier REPLACES the additive exact/qualified-segment bonuses this
/// function used to carry. Those were tiers wearing a score: the adapter's
/// relevance has no ceiling, so any constant large enough to mean "ranks
/// above" is a constant some legitimate relevance eventually beats.
pub fn rerank(mut hits: Vec<SearchHit>, query: &str) -> Vec<SearchHit> {
    rerank_page(&mut hits, query);
    hits
}

pub(crate) fn rerank_page(hits: &mut [SearchHit], query: &str) {
    let segments = tokenize_qualified(query);
    let last_segment = segments.last().copied();

    for hit in hits.iter_mut() {
        hit.match_tier = if hit.name.eq_ignore_ascii_case(query) {
            MatchTier::ExactQuery
        } else if last_segment.is_some_and(|segment| hit.name.eq_ignore_ascii_case(segment)) {
            MatchTier::QualifiedSegment
        } else {
            MatchTier::Blended
        };
        if is_behavior_kind(&hit.kind) {
            hit.score += BEHAVIOR_KIND_BONUS;
        }
    }

    hits.sort_by(|a, b| {
        b.match_tier.cmp(&a.match_tier).then_with(|| {
            b.score
                .partial_cmp(&a.score)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
}

/// The resolved weighted-graph tuning parameters the [`blend`] pass consumes,
/// mirroring `hylla-config`'s `WeightsConfig` without its provenance.
///
/// Deliberately a local struct, NOT a `hylla_config::WeightsConfig`:
/// `hylla-search` is a leaf projection crate that does not (and should not)
/// depend on `hylla-config` — the caller (the MCP search leg) resolves the
/// config through the ONE cascade and hands the `.value`s down.
///
/// **Every field is a DOMAIN TYPE, not an `f64`.** A stage's precondition then
/// holds because the value could not have been made otherwise, and the
/// resolver's check is the same check: both sides call `hylla_model::weights`.
/// Holds ZERO in-code constants: every value
/// originates from `WeightsConfig`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct BlendWeights {
    /// Blend weight of the veracity factor `g` (`weights.veracity_weight`).
    pub veracity_weight: UnitWeight,
    /// Blend weight of the activation factor `r` (`weights.activation_weight`).
    pub activation_weight: UnitWeight,
    /// UCB exploration coefficient `c` (`weights.ucb_c`), scaling
    /// [`explore`]'s bid. NOT a term in the relevance score.
    pub ucb_c: NonNegativeWeight,
    /// Activation decay half-life in SNAPSHOTS (bands)
    /// (`weights.decay_half_life_snapshots`); passed verbatim to [`decayed`].
    pub decay_half_life_snapshots: PositiveWeight,
    /// Activation decay floor (`weights.decay_floor`); passed verbatim to
    /// [`decayed`].
    pub decay_floor: UnitWeight,
    /// Top of the shared normalised range (`weights.base_scale`).
    pub base_scale: BaseScale,
    /// Adapter relevance normalising to half of `base_scale`
    /// (`weights.relevance_half_saturation`).
    pub relevance_half_saturation: PositiveWeight,
    /// Share of the served positions [`explore`] owns
    /// (`weights.explore_tail_fraction`).
    pub explore_tail_fraction: UnitWeight,
    /// Multiple of the caller's `k` the vector leg retrieves
    /// (`weights.retrieve_depth`).
    pub retrieve_depth: DepthMultiple,
}

/// Expresses a cosine similarity on the shared `[0, base_scale]` range.
///
/// Cosine's bounds are known a priori — `[-1, 1]`, whatever the corpus — so
/// `(s + 1) / 2` is a DECLARED bound in the strongest sense: there is nothing
/// here a host could declare differently, and nothing is read off the page.
///
/// **Strictly increasing in `f64`; in the SERVED `f32`, monotone
/// NON-decreasing.** `f32`'s resolution near `base_scale/2` is coarser than its
/// own near `0`, so adjacent similarities TIE — at the shipped `base_scale` the
/// two largest values at or below `1.0` both serve `10.0`. It never INVERTS: a
/// nearer hit never ranks under a further one. Both are measured in this
/// module's tests.
///
/// **This is what stops veracity PROMOTING a poor hit.** The gate multiplies,
/// and the adapter's raw base is cosine in `[-1, 1]`; multiplying a NEGATIVE
/// base by `g < 1` makes it LESS negative, so a retracted opposed-vector hit
/// rose. On a non-negative range the same multiplication can only demote.
///
/// The `[0, base_scale]` claim rests on the SCALE, which is why the parameter
/// is a [`BaseScale`] and not an `f64`: at a declared `0` every hit serves
/// `0.0`, at a NaN every hit serves NaN, and at a negative scale the whole
/// range is negative.
///
/// **A NaN similarity serves the range FLOOR, which is the sibling's behaviour
/// on the same input.** `f64::clamp` PROPAGATES NaN, so the interval this
/// function claims would not hold on the one input that satisfies no comparison:
/// a NaN is neither ordered by the sort nor excluded by the range, and serde
/// writes it out as `null`. The floor is the only value on the range that cannot
/// promote, and a similarity that is not a number carries no similarity to rank
/// on. `±∞` needs nothing extra — it is ordered, so the clamp takes it.
#[must_use]
pub fn normalize_cosine(similarity: f32, base_scale: BaseScale) -> f32 {
    let unit = (nan_to_floor(f64::from(similarity), -1.0).clamp(-1.0, 1.0) + 1.0) / 2.0;
    #[allow(clippy::cast_possible_truncation)]
    {
        (unit * base_scale.get()) as f32
    }
}

/// `value`, or `floor` when `value` is NaN.
///
/// Shared by both normalisers so the two constructors of one [`Normalized`]
/// cannot disagree about the input no comparison accepts.
fn nan_to_floor(value: f64, floor: f64) -> f64 {
    if value.is_nan() { floor } else { value }
}

/// Expresses an unbounded, non-negative adapter relevance (bm25) on the shared
/// `[0, base_scale]` range.
///
/// bm25 has NO ceiling, so there is no bound to divide by and a bound taken
/// from the returned page would make one hit's score a function of the others.
/// An arctan squash needs only a DECLARED reference point:
/// `half_saturation` is the relevance that lands at half of `base_scale`.
///
/// **THE BOUND IS NOT A CAP: nothing is discarded at or above it.** The squash
/// is strictly increasing in `f64` and only approaches `base_scale`, so the
/// bound stops the keyword leg claiming an arbitrarily larger share of one blend
/// than any cosine hit can — it does not truncate a score.
///
/// **The SERVED value is `f32`, and there the claim narrows: monotone
/// NON-decreasing.** The output climbs toward `base_scale` and `f32` holds
/// finitely many values below it, so past a saturation RATIO
/// (`relevance / half_saturation`) every relevance is exactly `base_scale` and
/// their order is gone. It never INVERTS — a rarer match never ranks under a
/// commoner one. That ratio is four decades above anything real bm25 produces,
/// but it is a ratio and `half_saturation` is DECLARED, so a small enough
/// declaration moves a whole corpus into it. Both are measured in this module's
/// tests.
///
/// A negative relevance (no adapter here produces one) floors at `0`, since the
/// gate must never see a negative base. **A NaN floors at `0` too, and says so
/// rather than relying on `f64::max` silently dropping it** — the two
/// constructors of one [`Normalized`] must agree on that input, and agreement
/// resting on which of two operands `max` happens to return is agreement a
/// refactor removes.
///
/// `half_saturation` is a DIVISOR, which is why it is a [`PositiveWeight`]: a
/// declared `0` sends every ratio to `inf`, `atan` to `π/2`, and every hit in
/// the page to exactly `base_scale` — one tie, no order, no report.
#[must_use]
pub fn normalize_relevance(
    relevance: f32,
    half_saturation: PositiveWeight,
    base_scale: BaseScale,
) -> f32 {
    let ratio = nan_to_floor(f64::from(relevance) / half_saturation.get(), 0.0).max(0.0);
    #[allow(clippy::cast_possible_truncation)]
    {
        (base_scale.get() * std::f64::consts::FRAC_2_PI * ratio.atan()) as f32
    }
}

/// Veracity blend factor `g` for one hit.
///
/// `None` (no external fact asserted) → neutral `1.0`: the blend NEVER
/// penalizes an unasserted node. Otherwise
/// `g = (1 - w) + w·veracity`: at `w = 1` veracity fully gates the score (a
/// retracted paper, `veracity = 0`, collapses `g` to `0` → suppressed, the
/// acceptance case); at `w = 0` veracity is ignored (`g ≡ 1`). Monotone
/// increasing in `veracity`, so a lower veracity never OUT-ranks a higher one.
///
/// `g ∈ [0, 1]`, so multiplying by it can only DEMOTE — the whole point of the
/// gate. BOTH inputs are TYPES, which is the only reason that is a guarantee
/// rather than a hope: `weight` is a [`UnitWeight`], `veracity` a
/// [`Veracity`]. Outside either domain `g` leaves `[0, 1]` and the gate
/// promotes instead: at `w = 2.0` a retracted hit serves `-5.225`, and at a
/// `veracity` of `5.0` a hit serves `27.5` on a range topping out at `10`.
fn veracity_factor(veracity: Option<Veracity>, weight: UnitWeight) -> f64 {
    match veracity {
        None => 1.0,
        Some(v) => (1.0 - weight.get()) + weight.get() * f64::from(v.get()),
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
fn activation_factor(decayed_r: f64, weight: UnitWeight) -> f64 {
    (1.0 - weight.get()) + weight.get() * decayed_r
}

/// UCB1 exploration bid for one hit (anti rich-get-richer).
///
/// `c · sqrt(ln(N) / n)` with Laplace smoothing `n = usage_count + 1`,
/// `N = total_retrievals + 1`, so a NEVER-served node (`usage_count = 0`) gets
/// the LARGEST FINITE bid rather than a div-by-zero `+∞`, and `ln(N) ≥ 0`
/// always (`N ≥ 1`). Strictly DECREASING in `usage_count` → a cold node
/// outbids a heavily-served one. `total_retrievals` is the CORPUS-WIDE trial
/// count read from storage; when it is `0` `ln(1) = 0` zeroes every bid, so
/// [`explore`] has nothing to separate and leaves the relevance order alone.
///
/// **A BID, NOT A SCORE.** It is unbounded in `N`, which grows forever, so
/// adding it to a bounded relevance guarantees that at some corpus size it
/// dominates — measured past `N ≈ 340`. [`explore`] consumes it to choose an
/// ORDER, where the magnitude cannot leak into a relevance number.
///
/// **Both counters come from outside — an [`Activation`] a caller builds and a
/// corpus sum a store answers — so the Laplace `+1` SATURATES.** At `u64::MAX`
/// the wrap is the worst outcome available: `n` becomes `0`, the bid becomes
/// `+∞`, and the MOST-served node in the corpus takes the reserved position
/// exploration holds for the least-served one. `u64::MAX` means maximally
/// served, and saturating is what says so — the bid stays the smallest there.
/// The cost is that the top two counts TIE rather than strictly ordering, which
/// the `f64` conversion already does four decades earlier.
fn ucb_bid(usage_count: u64, total_retrievals: u64, c: NonNegativeWeight) -> f64 {
    let n = usage_count.saturating_add(1) as f64;
    let big_n = total_retrievals.saturating_add(1) as f64;
    c.get() * (big_n.ln() / n).sqrt()
}

/// A hit list whose every `score` sits on the shared non-negative
/// `[0, base_scale]` range, which only this module's normalisers can produce.
///
/// [`blend`] multiplies, and a NEGATIVE base multiplied by `g < 1` gets LESS
/// negative — so on raw cosine a retracted hit RISES. Measured through the
/// public API: `[refuted(-0.3, veracity 0), clean(-0.8, veracity None)]` blends
/// to `[refuted, clean]` raw, and to `[clean, refuted]` once normalised. The
/// field is private and no constructor is exported, so a caller cannot skip the
/// stage rather than merely being told not to.
///
/// The range holds for EVERY `f32` a score can be, NaN included: `[0,
/// base_scale]` excludes a NaN, and downstream a NaN is neither ordered by a
/// `partial_cmp` sort nor dropped, so BOTH constructors floor one to the bottom
/// of the range. The two routes agreeing there is this TYPE's claim, not either
/// function's.
///
/// **The range is the SCALE'S guarantee as much as the stage's**, so both
/// constructors take [`BaseScale`] rather than an `f64`. A stage that RAN
/// against a scale nothing can work on is not a stage that normalised: at a
/// declared `0` the whole page serves `0.0`, at NaN it serves NaN, and at a
/// negative scale the range is `[-base_scale, 0]` — the negative base this type
/// exists to forbid, reintroduced by the argument.
///
/// ```compile_fail
/// // The seal: no caller outside this crate can assert the range.
/// let sealed = hylla_search::Normalized(Vec::new());
/// ```
///
/// ```compile_fail
/// // The scale seal: no caller can normalise against a bare number.
/// hylla_search::Normalized::from_cosine(Vec::new(), 0.0);
/// ```
///
/// The positive control — the same call through the domain type — compiles,
/// so the refusal above is the SCALE and not an unrelated error:
///
/// ```
/// let scale = hylla_model::BaseScale::new(10.0).unwrap();
/// hylla_search::Normalized::from_cosine(Vec::new(), scale);
/// ```
///
/// And the scale that broke the stage is refused at the only place it can be
/// made, which a `compile_fail` cannot show:
///
/// ```
/// assert!(hylla_model::BaseScale::new(0.0).is_err());
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Normalized(Vec<SearchHit>);

impl Normalized {
    /// The cosine leg's normalisation stage: every hit's raw similarity
    /// expressed on the shared range by [`normalize_cosine`].
    #[must_use]
    pub fn from_cosine(mut hits: Vec<SearchHit>, base_scale: BaseScale) -> Self {
        for hit in &mut hits {
            hit.score = normalize_cosine(hit.score, base_scale);
        }
        Self(hits)
    }

    /// The keyword leg's normalisation stage: every hit's unbounded adapter
    /// relevance squashed onto the shared range by [`normalize_relevance`].
    #[must_use]
    pub fn from_relevance(
        mut hits: Vec<SearchHit>,
        half_saturation: PositiveWeight,
        base_scale: BaseScale,
    ) -> Self {
        for hit in &mut hits {
            hit.score = normalize_relevance(hit.score, half_saturation, base_scale);
        }
        Self(hits)
    }

    /// The graph leg's normalisation stage: a hit `depth` hops from a seed scores
    /// `base_scale · hop_decay^depth`.
    ///
    /// Hop distance has no scale of its own to read off, so the DECLARED decay is
    /// the bound: a seed sits at the top of the range, and each hop keeps
    /// `hop_decay` of the one before. A [`UnitWeight`] keeps every score inside
    /// `[0, base_scale]`; at `0` only the seeds score.
    #[must_use]
    pub fn from_hop_depth(
        hits: Vec<(SearchHit, u32)>,
        hop_decay: UnitWeight,
        base_scale: BaseScale,
    ) -> Self {
        Self(
            hits.into_iter()
                .map(|(mut hit, depth)| {
                    let factor = hop_decay
                        .get()
                        .powi(i32::try_from(depth).unwrap_or(i32::MAX));
                    #[allow(clippy::cast_possible_truncation)]
                    {
                        hit.score = (base_scale.get() * factor) as f32;
                    }
                    hit
                })
                .collect(),
        )
    }

    /// The staged hits, each on the shared range.
    #[must_use]
    pub fn as_slice(&self) -> &[SearchHit] {
        &self.0
    }

    /// Keeps the hits `admit` accepts and counts the rest. Dropping a hit cannot
    /// move another off the range, so the result is still staged.
    #[must_use]
    pub fn retain(mut self, admit: impl Fn(&SearchHit) -> bool) -> (Self, usize) {
        let before = self.0.len();
        self.0.retain(|hit| admit(hit));
        let dropped = before - self.0.len();
        (self, dropped)
    }

    /// How many hits are staged, so a caller can size the window it will serve
    /// without leaving the type.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.len()
    }

    /// True when the stage holds nothing to blend.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

/// The fusion stage: one score per node, the WEIGHTED MEAN of every leg's
/// normalised score, a node a leg did not return counting `0` on that leg.
///
/// A mean, not a sum, because every leg already sits on `[0, base_scale]` and a
/// mean of values on one range stays on it — so the output is still a
/// [`Normalized`] and the multiplicative blend downstream keeps its guarantee.
/// A sum would widen the range with every leg a query added.
///
/// The FIRST leg holding a node supplies its row fields; a later leg fills what
/// the earlier one left empty (`matched_facet`, `approximate`, `language`), and
/// the highest [`MatchTier`] any leg assigned is kept, so an exact name match
/// still ranks above the blended set however the other legs scored it.
///
/// `None` when the weights sum to zero: every node would fuse to `0/0`, and a
/// query that weighted nothing has asked for no order.
#[must_use]
pub fn fuse(legs: Vec<(Normalized, UnitWeight)>) -> Option<Normalized> {
    let total: f64 = legs.iter().map(|(_, w)| w.get()).sum();
    if total <= 0.0 {
        return None;
    }
    let mut order: Vec<SearchHit> = Vec::new();
    let mut index: HashMap<NodeId, usize> = HashMap::new();
    let mut sums: Vec<f64> = Vec::new();
    for (leg, weight) in legs {
        for hit in leg.0 {
            let contribution = f64::from(hit.score) * weight.get();
            match index.get(&hit.id) {
                Some(&at) => {
                    sums[at] += contribution;
                    let kept = &mut order[at];
                    kept.match_tier = kept.match_tier.max(hit.match_tier);
                    if kept.matched_facet.is_none() {
                        kept.matched_facet = hit.matched_facet;
                    }
                    if kept.approximate.is_none() {
                        kept.approximate = hit.approximate;
                    }
                    if kept.language.is_none() {
                        kept.language = hit.language;
                    }
                }
                None => {
                    index.insert(hit.id.clone(), order.len());
                    sums.push(contribution);
                    order.push(hit);
                }
            }
        }
    }
    for (hit, sum) in order.iter_mut().zip(sums) {
        #[allow(clippy::cast_possible_truncation)]
        {
            hit.score = (sum / total) as f32;
        }
    }
    Some(Normalized(order))
}

/// A hit list SORTED TIER-FIRST, which only [`blend`] can produce.
///
/// [`explore`] finds the tiered head by scanning for the first
/// [`MatchTier::Blended`] hit, and that scan is only correct on a tier-sorted
/// list: on an unsorted one an `ExactQuery` hit sitting low is swept into the
/// exploration tail and marked a pick, which is exactly what `explore` promises
/// never happens. The field is private and no constructor is exported, so the
/// precondition cannot be violated rather than merely being written down.
///
/// Exploration permutes WITHIN the blended region, so its output is still
/// tier-sorted; it is returned as a plain `Vec` because [`truncate`] is the next
/// stage and needs nothing from this type.
///
/// ```compile_fail
/// // The seal: no caller outside this crate can assert the sort.
/// let sealed = hylla_search::Ranked(Vec::new());
/// ```
#[derive(Debug, Clone, PartialEq)]
pub struct Ranked(Vec<SearchHit>);

impl Ranked {
    /// The ranked hits, best first.
    #[must_use]
    pub fn as_slice(&self) -> &[SearchHit] {
        &self.0
    }

    /// Unwraps to a plain `Vec`. Leaving the type is safe in a way that entering
    /// it is not: the invariant constrains what reaches [`explore`].
    #[must_use]
    pub fn into_inner(self) -> Vec<SearchHit> {
        self.0
    }
}

/// Applies veracity and activation to the FUSED relevance:
/// `final = fused · g(veracity) · r(activation)`, overwriting `hit.score` and
/// sorting tier first.
///
/// PURELY MULTIPLICATIVE over an already-[`Normalized`] list. Both halves are
/// load-bearing: a negative base gets LESS negative when multiplied by `g < 1`,
/// so veracity would PROMOTE a poor hit, and an additive term here would put a
/// quantity with no fixed size into a bounded sum. The range is a TYPE rather
/// than a sentence, so skipping the normalisation stage is unexpressible.
///
/// **The OUTPUT stays on the same `[0, base_scale]` range the input is on**,
/// which is what makes the range a stage-to-stage invariant rather than one
/// stage's claim: `g` and `r` are each `(1 - w) + w·x` over `w ∈ [0, 1]` and
/// `x ∈ [0, 1]`, so both land in `[0, 1]` and their product can only shrink the
/// base. `w` is a [`UnitWeight`]; `x` is a [`Veracity`], or a [`decayed`]
/// multiplier floored into `[floor, 1]`. Every one of those is a TYPE — a hit
/// whose veracity would break the range cannot be made, decoded or read out of
/// a row.
///
/// [`MatchTier`] sorts FIRST: a name the caller literally wrote is a different
/// kind of answer from a relevance number, and no score decides it.
///
/// Ties break on `g` descending, because a MULTIPLICATIVE gate cannot separate
/// hits whose base is `0`: there the product is `0` at every veracity, so a
/// score-only sort would leave a retracted hit wherever the caller's input
/// order put it — for the vector leg, wherever the index's distance tie-break
/// put it. The tie-break reads `g`, not raw veracity, so a declared
/// `veracity_weight` of `0` keeps it inert.
///
/// `now` is the recency reference the activation decay measures distance
/// FROM — the MCP leg passes the read's resolved pin snapshot, so recency is
/// judged consistently with the temporal read.
///
/// Signal sourcing (zero fabricated data):
/// - `veracity` rides on each [`SearchHit`] (projected straight from the
///   `nodes.veracity` column by the FTS adapter — no per-hit node refetch).
/// - `activations` is the batch [`Activation`] map for exactly these hit ids;
///   an id ABSENT from it is "never served" → treated as `usage_count = 0`
///   (so `decayed` returns the floor), NEVER a fabricated zero-recency row.
///
/// **Node-level `confidence` is deliberately OMITTED (OQ3).** `confidence` is
/// an EDGE-only provenance-trust weight (`hylla_model::edge.rs`); a
/// [`SearchHit`] is a NODE projection with no single confidence to blend, so
/// the multiplicative blend is `veracity · activation` only — the `h(trust)`
/// factor of the full formula stays edge-scoped and out of the node-rank
/// blend until edge-aware rerank lands (TrustRank = EG1-deferred).
///
/// An un-normalised list cannot be handed to this stage:
///
/// ```compile_fail
/// # use std::collections::HashMap;
/// # use hylla_model::weights::*;
/// # let weights = hylla_search::BlendWeights {
/// #     veracity_weight: UnitWeight::new(1.0).unwrap(),
/// #     activation_weight: UnitWeight::new(0.5).unwrap(),
/// #     ucb_c: NonNegativeWeight::new(1.4).unwrap(),
/// #     decay_half_life_snapshots: PositiveWeight::new(30.0).unwrap(),
/// #     decay_floor: UnitWeight::new(0.1).unwrap(),
/// #     base_scale: BaseScale::new(10.0).unwrap(),
/// #     relevance_half_saturation: PositiveWeight::new(10.0).unwrap(),
/// #     explore_tail_fraction: UnitWeight::new(0.25).unwrap(),
/// #     retrieve_depth: DepthMultiple::new(3.0).unwrap(),
/// # };
/// let now = hylla_model::Snapshot::committed(1).unwrap();
/// let hits: Vec<hylla_model::SearchHit> = Vec::new();
/// hylla_search::blend(hits, &HashMap::new(), &weights, now);
/// ```
///
/// The positive control — the same call through the normalisation stage —
/// compiles:
///
/// ```
/// # use std::collections::HashMap;
/// # use hylla_model::weights::*;
/// # let weights = hylla_search::BlendWeights {
/// #     veracity_weight: UnitWeight::new(1.0).unwrap(),
/// #     activation_weight: UnitWeight::new(0.5).unwrap(),
/// #     ucb_c: NonNegativeWeight::new(1.4).unwrap(),
/// #     decay_half_life_snapshots: PositiveWeight::new(30.0).unwrap(),
/// #     decay_floor: UnitWeight::new(0.1).unwrap(),
/// #     base_scale: BaseScale::new(10.0).unwrap(),
/// #     relevance_half_saturation: PositiveWeight::new(10.0).unwrap(),
/// #     explore_tail_fraction: UnitWeight::new(0.25).unwrap(),
/// #     retrieve_depth: DepthMultiple::new(3.0).unwrap(),
/// # };
/// let now = hylla_model::Snapshot::committed(1).unwrap();
/// let staged = hylla_search::Normalized::from_cosine(Vec::new(), weights.base_scale);
/// hylla_search::blend(staged, &HashMap::new(), &weights, now);
/// ```
pub fn blend(
    normalized: Normalized,
    activations: &HashMap<NodeId, Activation>,
    weights: &BlendWeights,
    now: Snapshot,
) -> Ranked {
    let mut hits = normalized.0;
    for hit in &mut hits {
        let g = veracity_factor(hit.veracity, weights.veracity_weight);
        let r = activation_factor(
            decayed_for(hit, activations, weights, now),
            weights.activation_weight,
        );
        hit.score = (hit.score as f64 * r * g) as f32;
    }

    hits.sort_by(|a, b| {
        b.match_tier
            .cmp(&a.match_tier)
            .then_with(|| {
                b.score
                    .partial_cmp(&a.score)
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .then_with(|| {
                veracity_factor(b.veracity, weights.veracity_weight)
                    .partial_cmp(&veracity_factor(a.veracity, weights.veracity_weight))
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
    });
    Ranked(hits)
}

/// One hit's decayed activation multiplier.
///
/// An id absent from `activations` is never-served: `usage_count 0` forces
/// `decayed` to the floor regardless of `last_used`, so `now` is a safe
/// distance-0 stand-in rather than a fabricated recency.
fn decayed_for(
    hit: &SearchHit,
    activations: &HashMap<NodeId, Activation>,
    weights: &BlendWeights,
    now: Snapshot,
) -> f64 {
    let (usage_count, last_used) = match activations.get(&hit.id) {
        Some(a) => (a.usage_count, a.last_used_snapshot),
        None => (0, now),
    };
    decayed(
        usage_count,
        last_used,
        now,
        weights.decay_half_life_snapshots,
        weights.decay_floor,
    ) as f64
}

/// The exploration STAGE: re-orders the tail of the served window by UCB bid,
/// marking every hit it lifted as [`SearchHit::explored`].
///
/// `k` is what the caller will actually be served. The top
/// `k - floor(k · explore_tail_fraction)` positions are relevance's, untouched.
/// The remaining positions are the exploration tail, and every hit from there
/// DOWN — including candidates the leg retrieved past `k` — competes for them
/// on `ucb_bid · g(veracity)`.
///
/// **"The top positions are relevance's" is the FRACTION'S guarantee**, which
/// is why it is a [`UnitWeight`]: above `1` the reserved tail is wider than the
/// window, `head` collapses to the tiered boundary, and the exploration bid
/// re-orders the ENTIRE blended region — measured at `2.0`, a four-hit page
/// came back exactly reversed.
///
/// **`g` gates the bid for the same reason it gates the score.** A retracted
/// node is by definition never-served and therefore draws the largest bid, so
/// an ungated exploration stage would hand withdrawn content a reserved
/// position — retraction PROMOTING what it exists to suppress.
///
/// A tier above [`MatchTier::Blended`] is never displaced and never a
/// candidate: an exact name match is not a relevance score, so exploration has
/// no claim on it. That rests on the input being tier-sorted, which is why the
/// input is a [`Ranked`] and not a `Vec`.
///
/// The sort is STABLE and the bid is `0` for everyone when the corpus has
/// recorded no trials, so a corpus with no activations comes out in exactly the
/// order [`blend`] produced — the regression bar this stage had to clear.
///
/// An unsorted list cannot be handed to this stage:
///
/// ```compile_fail
/// # use std::collections::HashMap;
/// # use hylla_model::weights::*;
/// # let weights = hylla_search::BlendWeights {
/// #     veracity_weight: UnitWeight::new(1.0).unwrap(),
/// #     activation_weight: UnitWeight::new(0.5).unwrap(),
/// #     ucb_c: NonNegativeWeight::new(1.4).unwrap(),
/// #     decay_half_life_snapshots: PositiveWeight::new(30.0).unwrap(),
/// #     decay_floor: UnitWeight::new(0.1).unwrap(),
/// #     base_scale: BaseScale::new(10.0).unwrap(),
/// #     relevance_half_saturation: PositiveWeight::new(10.0).unwrap(),
/// #     explore_tail_fraction: UnitWeight::new(0.25).unwrap(),
/// #     retrieve_depth: DepthMultiple::new(3.0).unwrap(),
/// # };
/// let hits: Vec<hylla_model::SearchHit> = Vec::new();
/// hylla_search::explore(hits, 4, &HashMap::new(), 0, &weights);
/// ```
///
/// The positive control — the same call through [`blend`] — compiles:
///
/// ```
/// # use std::collections::HashMap;
/// # use hylla_model::weights::*;
/// # let weights = hylla_search::BlendWeights {
/// #     veracity_weight: UnitWeight::new(1.0).unwrap(),
/// #     activation_weight: UnitWeight::new(0.5).unwrap(),
/// #     ucb_c: NonNegativeWeight::new(1.4).unwrap(),
/// #     decay_half_life_snapshots: PositiveWeight::new(30.0).unwrap(),
/// #     decay_floor: UnitWeight::new(0.1).unwrap(),
/// #     base_scale: BaseScale::new(10.0).unwrap(),
/// #     relevance_half_saturation: PositiveWeight::new(10.0).unwrap(),
/// #     explore_tail_fraction: UnitWeight::new(0.25).unwrap(),
/// #     retrieve_depth: DepthMultiple::new(3.0).unwrap(),
/// # };
/// let now = hylla_model::Snapshot::committed(1).unwrap();
/// let staged = hylla_search::Normalized::from_cosine(Vec::new(), weights.base_scale);
/// let ranked = hylla_search::blend(staged, &HashMap::new(), &weights, now);
/// hylla_search::explore(ranked, 4, &HashMap::new(), 0, &weights);
/// ```
pub fn explore(
    ranked: Ranked,
    k: usize,
    activations: &HashMap<NodeId, Activation>,
    total_retrievals: u64,
    weights: &BlendWeights,
) -> Vec<SearchHit> {
    let mut hits = ranked.0;
    let tiered = hits
        .iter()
        .position(|hit| hit.match_tier == MatchTier::Blended)
        .unwrap_or(hits.len());
    let window = k.min(hits.len());
    #[allow(clippy::cast_precision_loss, clippy::cast_possible_truncation)]
    let reserved = (window as f64 * weights.explore_tail_fraction.get()) as usize;
    let head = tiered.max(window.saturating_sub(reserved));
    if reserved == 0 || head >= hits.len() {
        return hits;
    }

    // The pre-sort position rides WITH each hit rather than being recovered by
    // id afterwards, because a page need not hold distinct ids — the imports
    // facet emits one hit per matching edge — and "did this hit move" must not
    // rest on that.
    let mut tail: Vec<(usize, SearchHit)> = hits.split_off(head).into_iter().enumerate().collect();
    tail.sort_by(|(_, a), (_, b)| {
        let bid = |hit: &SearchHit| {
            let usage = activations.get(&hit.id).map_or(0, |a| a.usage_count);
            ucb_bid(usage, total_retrievals, weights.ucb_c)
                * veracity_factor(hit.veracity, weights.veracity_weight)
        };
        bid(b)
            .partial_cmp(&bid(a))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    hits.extend(
        tail.into_iter()
            .enumerate()
            .map(|(offset, (was, mut hit))| {
                if was > offset {
                    hit.explored = Some(true);
                }
                hit
            }),
    );
    hits
}

/// Cuts a ranked list to the caller's `k`, reporting what was cut.
///
/// LAST in the pipeline. Truncating earlier would decide the page from a
/// relevance order the later stages had not finished producing, and the count
/// is what keeps the cut from reading as a complete answer.
#[must_use]
pub fn truncate(mut hits: Vec<SearchHit>, k: usize) -> Budgeted<SearchHit> {
    let elided = hits.len().saturating_sub(k);
    hits.truncate(k);
    Budgeted {
        items: hits,
        elided,
    }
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

/// The shipped weight defaults (`hylla_config::WEIGHTS_DEFAULTS_TOML`), so a
/// test blends at the values a host resolves when it declares nothing.
///
/// Test-only, and in the production module rather than one test module because
/// three of them need it and a second copy of these numbers is a second thing
/// to update.
#[cfg(test)]
pub(crate) fn shipped_default_weights() -> BlendWeights {
    BlendWeights {
        veracity_weight: UnitWeight::new(1.0).unwrap(),
        activation_weight: UnitWeight::new(0.5).unwrap(),
        ucb_c: NonNegativeWeight::new(std::f64::consts::SQRT_2).unwrap(),
        decay_half_life_snapshots: PositiveWeight::new(30.0).unwrap(),
        decay_floor: UnitWeight::new(0.1).unwrap(),
        base_scale: BaseScale::new(10.0).unwrap(),
        relevance_half_saturation: PositiveWeight::new(10.0).unwrap(),
        explore_tail_fraction: UnitWeight::new(0.25).unwrap(),
        retrieve_depth: DepthMultiple::new(3.0).unwrap(),
    }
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
            match_tier: MatchTier::Blended,
            explored: None,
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

    use super::shipped_default_weights as w;

    fn uw(value: f64) -> UnitWeight {
        UnitWeight::new(value).unwrap()
    }

    fn vr(value: f32) -> Veracity {
        Veracity::new(value).unwrap()
    }

    fn hit_v(name: &str, score: f32, veracity: Option<f32>) -> SearchHit {
        let mut h = hit(name, "code.Function", score);
        h.veracity = veracity.map(vr);
        h
    }

    /// These tests set scores ALREADY on the shared range, so they enter the
    /// stage directly rather than through a normaliser that would move them.
    fn staged(hits: Vec<SearchHit>) -> Normalized {
        Normalized(hits)
    }

    #[test]
    fn veracity_factor_none_is_neutral_never_penalized() {
        // None = no external fact → 1.0 at every weight.
        assert_eq!(veracity_factor(None, uw(1.0)), 1.0);
        assert_eq!(veracity_factor(None, uw(0.5)), 1.0);
        assert_eq!(veracity_factor(None, uw(0.0)), 1.0);
    }

    #[test]
    fn veracity_factor_full_weight_gates_retraction_to_zero() {
        assert_eq!(veracity_factor(Some(vr(0.0)), uw(1.0)), 0.0); // retracted → suppressed
        assert_eq!(veracity_factor(Some(vr(1.0)), uw(1.0)), 1.0); // fully veracious → untouched
        assert_eq!(veracity_factor(Some(vr(0.5)), uw(1.0)), 0.5); // concern → half
    }

    #[test]
    fn veracity_factor_zero_weight_ignores_veracity() {
        // w = 0 ⇒ g ≡ 1 regardless of veracity.
        assert_eq!(veracity_factor(Some(vr(0.0)), uw(0.0)), 1.0);
        assert_eq!(veracity_factor(Some(vr(0.3)), uw(0.0)), 1.0);
    }

    /// `g` gates, so it may never leave `[0, 1]`: a factor above `1` PROMOTES
    /// and a negative one inverts the order. Over the whole domain BOTH types
    /// admit — the weight's and the veracity's.
    #[test]
    fn the_veracity_factor_stays_within_zero_and_one_over_the_whole_domain() {
        for weight in [0.0, 0.001, 0.25, 0.5, 0.999, 1.0] {
            for veracity in [0.0f32, 0.1, 0.5, 0.9, 1.0] {
                let g = veracity_factor(Some(vr(veracity)), uw(weight));
                assert!(
                    (0.0..=1.0).contains(&g),
                    "g({veracity}, w={weight}) = {g} left [0, 1]"
                );
            }
        }
    }

    #[test]
    fn activation_factor_bounds_are_ignore_at_zero_passthrough_at_one() {
        assert_eq!(activation_factor(0.42, uw(0.0)), 1.0); // usage ignored
        assert_eq!(activation_factor(0.42, uw(1.0)), 0.42); // full passthrough
    }

    #[test]
    fn ucb_bid_is_monotone_decreasing_in_usage_cold_node_bids_highest() {
        let n = 100; // some total pulls so ln(N) > 0
        let cold = ucb_bid(0, n, w().ucb_c);
        let warm = ucb_bid(5, n, w().ucb_c);
        let hot = ucb_bid(50, n, w().ucb_c);
        assert!(
            cold > warm && warm > hot,
            "cold {cold} warm {warm} hot {hot}"
        );
        assert!(cold > 0.0, "a never-served node outbids every served one");
    }

    /// Both counters come from outside, so the Laplace `+1` must survive the top
    /// of `u64`. Wrapping sends `n` to `0` and the bid to `+∞`, handing the
    /// reserved tail to the MOST-served node; wrapping `N` sends `ln(0)` to
    /// `-∞` and every bid to NaN.
    #[test]
    fn a_maxed_out_counter_saturates_rather_than_inverting_the_bid() {
        let c = w().ucb_c;
        let maxed = ucb_bid(u64::MAX, 5_000, c);
        assert!(maxed.is_finite() && maxed > 0.0, "maxed usage bid {maxed}");
        assert!(
            maxed < ucb_bid(u64::MAX - 1_000_000, 5_000, c),
            "a maxed count must bid LOWEST, never highest"
        );
        let maxed_trials = ucb_bid(0, u64::MAX, c);
        assert!(
            maxed_trials.is_finite() && maxed_trials > ucb_bid(0, 5_000, c),
            "maxed trial count bid {maxed_trials}"
        );
    }

    #[test]
    fn ucb_bid_is_zero_when_no_pulls_recorded_yet() {
        // total_retrievals 0 ⇒ ln(1) = 0 ⇒ no exploration signal for anyone.
        assert_eq!(ucb_bid(0, 0, w().ucb_c), 0.0);
    }

    /// Why exploration may not be a term in the sum: the bid grows without
    /// bound in `N` and `N` grows forever, so past a corpus size a single bid
    /// exceeds the ENTIRE range it would be added to. The stage is the only
    /// place its magnitude cannot leak into a relevance number.
    #[test]
    fn an_exploration_bid_outgrows_the_whole_shared_base_range() {
        // Raw cosine's entire range is 2 wide.
        assert!(
            ucb_bid(0, 340, w().ucb_c) > 2.0,
            "by the measured inversion point the bid already exceeds the whole cosine range"
        );
        for n in [10_000u64, 1_000_000, 1_000_000_000] {
            assert!(
                ucb_bid(0, n, w().ucb_c) > 0.0,
                "the bid never stops growing at N={n}"
            );
        }
        assert!(
            ucb_bid(0, 1_000_000_000, w().ucb_c) > ucb_bid(0, 10_000, w().ucb_c),
            "N grows forever and so does the bid"
        );
    }

    #[test]
    fn blend_drops_a_retracted_hit_below_an_equal_scored_clean_hit() {
        // Equal base relevance; the ONLY difference is veracity.
        let retracted = hit_v("retracted", 5.0, Some(0.0));
        let clean = hit_v("clean", 5.0, None);
        let ranked = blend(
            staged(vec![retracted, clean]),
            &HashMap::new(),
            &w(),
            Snapshot::committed(1).unwrap(),
        );
        assert_eq!(
            ranked.as_slice()[0].name.as_str(),
            "clean",
            "veracity 0 must suppress the retracted hit under the equal clean one"
        );
    }

    /// A zero base collapses the gate: `0·r·g` is `0` at EVERY `g`, so the
    /// retracted and the clean hit blend to the same number and only the
    /// tie-break decides. Input order puts the retracted one first, which is
    /// what the vector index's distance tie-break hands over.
    #[test]
    fn blend_suppresses_a_retracted_hit_tied_at_a_zero_base_with_a_clean_one() {
        let retracted = hit_v("retracted", 0.0, Some(0.0));
        let clean = hit_v("clean", 0.0, None);
        let ranked = blend(
            staged(vec![retracted, clean]),
            &HashMap::new(),
            &w(),
            Snapshot::committed(1).unwrap(),
        );
        let ranked = ranked.as_slice();
        assert_eq!(ranked[0].score, ranked[1].score, "control: the gate ties");
        assert_eq!(
            ranked[0].name.as_str(),
            "clean",
            "a tie must not leave the retracted hit where the index put it"
        );
    }

    /// The tie-break reads the declared weight, not raw veracity: at weight 0
    /// the caller declared veracity irrelevant, so it must not reorder.
    #[test]
    fn blend_tie_break_is_inert_when_veracity_weight_is_zero() {
        let weights = BlendWeights {
            veracity_weight: uw(0.0),
            ..w()
        };
        let retracted = hit_v("retracted", 0.0, Some(0.0));
        let clean = hit_v("clean", 0.0, None);
        let ranked = blend(
            staged(vec![retracted, clean]),
            &HashMap::new(),
            &weights,
            Snapshot::committed(1).unwrap(),
        );
        assert_eq!(ranked.as_slice()[0].name.as_str(), "retracted");
    }

    #[test]
    fn blend_none_veracity_ranks_by_raw_score_never_perturbed_by_veracity() {
        // Two unasserted (None) hits: g ≡ 1 for both, so ordering follows raw
        // score — veracity introduces no penalty/boost when absent.
        let hi = hit_v("hi", 9.0, None);
        let lo = hit_v("lo", 1.0, None);
        let ranked = blend(
            staged(vec![lo, hi]),
            &HashMap::new(),
            &w(),
            Snapshot::committed(1).unwrap(),
        );
        let ranked = ranked.as_slice();
        assert_eq!(ranked[0].name.as_str(), "hi");
        assert_eq!(ranked[1].name.as_str(), "lo");
    }

    /// A served activation row for `usage_count` pulls.
    fn served(usage_count: u64) -> Activation {
        Activation {
            usage_count,
            last_used_snapshot: Snapshot::committed(1).unwrap(),
        }
    }

    /// A ranked list of `n` hits, best first, named `h0`..`hn`.
    fn ranked(n: usize) -> Vec<SearchHit> {
        #[allow(clippy::cast_precision_loss)]
        (0..n)
            .map(|i| hit_v(&format!("h{i}"), (n - i) as f32, None))
            .collect()
    }

    /// The only route into [`explore`], here as everywhere: the exploration
    /// stage reads a blended list, so these tests feed it one.
    fn blended(
        hits: Vec<SearchHit>,
        activations: &HashMap<NodeId, Activation>,
        weights: &BlendWeights,
    ) -> Ranked {
        blend(
            staged(hits),
            activations,
            weights,
            Snapshot::committed(1).unwrap(),
        )
    }

    #[test]
    fn explore_lifts_a_never_served_node_into_the_reserved_tail_and_says_so() {
        let hits = ranked(8);
        let cold = hits[7].id.clone();
        let mut acts = HashMap::new();
        for hit in &hits[..7] {
            acts.insert(hit.id.clone(), served(500));
        }
        // tail = floor(8 · 0.25) = 2, so the reserved positions are 6 and 7.
        let out = explore(blended(hits, &acts, &w()), 8, &acts, 3_500, &w());
        assert_eq!(
            out[6].id, cold,
            "the coldest node takes the first tail slot"
        );
        assert_eq!(out[6].explored, Some(true));
        assert!(
            out[..6].iter().all(|h| h.explored.is_none()),
            "relevance owns every position above the tail"
        );
        assert_eq!(
            out[..6]
                .iter()
                .map(|h| h.name.to_string())
                .collect::<Vec<_>>(),
            vec!["h0", "h1", "h2", "h3", "h4", "h5"],
            "the head order is not exploration's to touch"
        );
    }

    /// The regression bar, at the stage that could break it: no activations
    /// means no trials, every bid is `0`, and a stable sort leaves the list
    /// exactly as the blend produced it — nothing moves and nothing is
    /// reported as explored.
    #[test]
    fn explore_is_inert_on_a_corpus_with_no_recorded_trials() {
        let hits = ranked(20);
        let before: Vec<String> = hits.iter().map(|h| h.name.to_string()).collect();
        let out = explore(
            blended(hits, &HashMap::new(), &w()),
            20,
            &HashMap::new(),
            0,
            &w(),
        );
        assert_eq!(
            out.iter().map(|h| h.name.to_string()).collect::<Vec<_>>(),
            before
        );
        assert!(out.iter().all(|h| h.explored.is_none()));
    }

    /// A declared `0.0` tail disables the stage outright — the knob is the
    /// operator's, not a compiled minimum.
    #[test]
    fn a_zero_declared_tail_fraction_disables_exploration() {
        let weights = BlendWeights {
            explore_tail_fraction: uw(0.0),
            ..w()
        };
        let hits = ranked(8);
        let before: Vec<String> = hits.iter().map(|h| h.name.to_string()).collect();
        let out = explore(
            blended(hits, &HashMap::new(), &weights),
            8,
            &HashMap::new(),
            5_000,
            &weights,
        );
        assert_eq!(
            out.iter().map(|h| h.name.to_string()).collect::<Vec<_>>(),
            before
        );
    }

    /// Fusion is a weighted MEAN: a node one leg missed counts `0` there, and the
    /// result stays on the shared range however many legs join — a sum would
    /// double the range with a second leg.
    #[test]
    fn fuse_takes_the_weighted_mean_and_keeps_the_highest_tier() {
        let mut exact = hit("a", "code.Function", 10.0);
        exact.match_tier = MatchTier::ExactQuery;
        let keyword = staged(vec![exact, hit("b", "code.Function", 4.0)]);
        let graph = staged(vec![
            hit("a", "code.Function", 10.0),
            hit("c", "code.Function", 10.0),
        ]);

        let fused = fuse(vec![(keyword, uw(1.0)), (graph, uw(0.5))]).expect("weighted");
        let by_name: HashMap<&str, &SearchHit> = fused
            .as_slice()
            .iter()
            .map(|h| (h.name.as_str(), h))
            .collect();
        assert_eq!(
            by_name["a"].score, 10.0,
            "top on both legs stays top of range"
        );
        assert!((by_name["b"].score - 4.0 / 1.5).abs() < 1e-6);
        assert!((by_name["c"].score - 5.0 / 1.5).abs() < 1e-6);
        assert_eq!(by_name["a"].match_tier, MatchTier::ExactQuery);
        assert!(
            fused
                .as_slice()
                .iter()
                .all(|h| (0.0..=10.0).contains(&h.score))
        );

        assert!(
            fuse(vec![(
                staged(vec![hit("a", "code.Function", 1.0)]),
                uw(0.0)
            )])
            .is_none(),
            "no weight, no order"
        );
    }

    #[test]
    fn explore_never_lifts_a_retracted_hit_into_a_reserved_position() {
        // The inversion the gate exists to stop: a retracted node is by
        // definition never-served, so it carries the LARGEST bid of all.
        let mut hits = ranked(8);
        hits[7].veracity = Some(vr(0.0));
        let retracted = hits[7].id.clone();
        let cold = hits[6].id.clone();
        let mut acts = HashMap::new();
        for hit in &hits[..6] {
            acts.insert(hit.id.clone(), served(500));
        }
        let out = explore(blended(hits, &acts, &w()), 8, &acts, 3_000, &w());
        assert_eq!(
            out[6].id, cold,
            "the clean cold node, not the retracted one, wins the reserved slot"
        );
        assert_eq!(out[7].id, retracted, "and the retracted one stays last");
    }

    /// Candidates the caller's `k` would not have served still compete for the
    /// reserved tail — that is what the vector leg's deeper retrieval buys.
    #[test]
    fn explore_draws_candidates_from_below_the_served_window() {
        let hits = ranked(12);
        let deep = hits[11].id.clone();
        let mut acts = HashMap::new();
        for hit in &hits[..11] {
            acts.insert(hit.id.clone(), served(500));
        }
        // k = 4, tail = floor(4 · 0.25) = 1, so position 3 is reserved.
        let out = explore(blended(hits, &acts, &w()), 4, &acts, 5_500, &w());
        assert_eq!(out[3].id, deep);
        assert_eq!(out[3].explored, Some(true));
    }

    /// A tier above the blended set is not a relevance score, so exploration
    /// neither displaces one nor promotes one.
    #[test]
    fn explore_never_displaces_a_tiered_hit() {
        let mut hits = ranked(4);
        for hit in &mut hits[..3] {
            hit.match_tier = MatchTier::ExactQuery;
        }
        let mut acts = HashMap::new();
        for hit in &hits[..3] {
            acts.insert(hit.id.clone(), served(500));
        }
        // k = 4, tail = 1, but three tiered hits sit above it.
        let out = explore(blended(hits, &acts, &w()), 4, &acts, 1_500, &w());
        assert_eq!(
            out.iter().map(|h| h.name.to_string()).collect::<Vec<_>>(),
            vec!["h0", "h1", "h2", "h3"]
        );
        assert!(out.iter().all(|h| h.explored.is_none()));
    }

    /// The input order the tier guarantee breaks on without the sort: a tiered
    /// hit LAST, never-served and therefore the top bidder. Reaching the stage
    /// only through [`blend`], it is sorted to the front and exploration has no
    /// claim on it.
    #[test]
    fn a_tiered_hit_arriving_last_is_sorted_out_of_explorations_reach() {
        let mut hits = ranked(8);
        hits[7].match_tier = MatchTier::ExactQuery;
        let tiered = hits[7].id.clone();
        let mut acts = HashMap::new();
        for hit in &hits[..7] {
            acts.insert(hit.id.clone(), served(500));
        }
        let out = explore(blended(hits, &acts, &w()), 8, &acts, 1_500, &w());
        assert_eq!(
            out[0].id, tiered,
            "the tier decides the position, not the bid"
        );
        assert!(
            out.iter().all(|h| h.id != tiered || h.explored.is_none()),
            "a tiered hit is never an exploration pick"
        );
    }

    #[test]
    fn truncate_cuts_to_k_last_and_reports_what_it_cut() {
        let cut = truncate(ranked(10), 4);
        assert_eq!(cut.items.len(), 4);
        assert_eq!(cut.elided, 6);
        assert_eq!(cut.items[0].name.as_str(), "h0");

        let whole = truncate(ranked(3), 10);
        assert_eq!(whole.items.len(), 3);
        assert_eq!(whole.elided, 0, "a cut that cut nothing must not claim one");
    }

    /// Both legs land on ONE range against bounds neither reads off the page,
    /// so one set of blend parameters means the same thing on each.
    ///
    /// The score axis is swept over the WHOLE `f32` domain, non-finite included:
    /// `[0, base_scale]` excludes NaN, and a leg serving one would break the
    /// range claim on that leg alone.
    #[test]
    fn both_legs_normalise_into_the_same_declared_range() {
        for similarity in [
            -1.0f32,
            -0.5,
            0.0,
            0.5,
            1.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MIN,
            f32::MAX,
        ] {
            let n = normalize_cosine(similarity, w().base_scale);
            assert!(
                f64::from(n) >= 0.0 && f64::from(n) <= w().base_scale.get(),
                "cosine {similarity} left the range at {n}"
            );
        }
        for relevance in [
            0.0f32,
            1.0,
            10.0,
            115.0,
            10_000.0,
            f32::NAN,
            f32::INFINITY,
            f32::NEG_INFINITY,
            f32::MIN,
            f32::MAX,
        ] {
            let n = normalize_relevance(relevance, w().relevance_half_saturation, w().base_scale);
            assert!(
                f64::from(n) >= 0.0 && f64::from(n) <= w().base_scale.get(),
                "relevance {relevance} left the range at {n}"
            );
        }
        assert_eq!(normalize_cosine(-1.0, w().base_scale), 0.0);
        #[allow(clippy::cast_possible_truncation)]
        let top = w().base_scale.get() as f32;
        assert_eq!(normalize_cosine(1.0, w().base_scale), top);
        // Two constructors of one type, ONE behaviour on the input no comparison
        // accepts: the range floor, which cannot promote.
        assert_eq!(normalize_cosine(f32::NAN, w().base_scale), 0.0);
        assert_eq!(
            normalize_relevance(f32::NAN, w().relevance_half_saturation, w().base_scale),
            0.0
        );
    }

    /// The ratio `relevance / half_saturation` this test sweeps in. A ratio,
    /// not a relevance, because `half_saturation` is DECLARED: the same
    /// relevance sits anywhere on this axis depending on what a host declared.
    fn squashed_at(ratio: f64) -> f32 {
        #[allow(clippy::cast_possible_truncation)]
        normalize_relevance(
            (ratio * w().relevance_half_saturation.get()) as f32,
            w().relevance_half_saturation,
            w().base_scale,
        )
    }

    /// **The measurement behind the squash's monotonicity claim.** `f64`
    /// strictly increases for ever; the SERVED `f32` cannot, because the output
    /// climbs toward `base_scale` and `f32` holds finitely many values below it.
    /// Pins the three properties that hold: strictly increasing across every
    /// ratio a corpus reaches, never inverting anywhere, and FULLY SATURATED —
    /// every relevance one number — at and above a measured ratio.
    #[test]
    fn the_squash_saturates_far_above_any_measured_relevance_and_inverts_nowhere() {
        // Real bm25 spans ~2e-6 to ~10.2 (tests/it/bm25_range_probe.rs); at the
        // shipped `half_saturation` that is ratio ~2e-7 to ~1. Four decades of
        // headroom above it are still strictly increasing.
        let mut previous = squashed_at(1e-9);
        for step in 1..=520 {
            let next = squashed_at(10f64.powf(-9.0 + f64::from(step) / 40.0));
            assert!(next > previous, "the squash stalled at step {step}");
            previous = next;
        }

        // Nowhere does it invert: a rarer match never ranks UNDER a commoner one,
        // whatever the corpus or the declaration.
        let mut previous = 0.0f32;
        for step in 0..=2000 {
            let next = squashed_at(10f64.powf(-9.0 + f64::from(step) / 40.0));
            assert!(next >= previous, "the squash inverted at step {step}");
            previous = next;
        }

        // And it does reach `base_scale` exactly, rather than approaching it for
        // ever: past the saturation ratio every relevance is ONE number and the
        // ordering among them is gone.
        let ceiling = f64::from(f32::MAX) / w().relevance_half_saturation.get();
        let top = squashed_at(ceiling);
        #[allow(clippy::cast_possible_truncation)]
        let base_scale_f32 = w().base_scale.get() as f32;
        assert_eq!(top, base_scale_f32);
        let (mut lo, mut hi) = (1.0f64, ceiling);
        for _ in 0..400 {
            let mid = (lo * hi).sqrt();
            if squashed_at(mid) == top {
                hi = mid
            } else {
                lo = mid
            }
        }
        assert!(
            (1e7..1e8).contains(&hi),
            "the saturation ratio left its measured decade: {hi:e}"
        );
        assert_eq!(squashed_at(hi), squashed_at(hi * 1e20));
    }

    /// **The measurement behind the cosine squash's monotonicity claim**, the
    /// twin of the bm25 one above. `f64` is strictly increasing; the SERVED
    /// `f32` is not, because `f32`'s resolution near `base_scale/2` is coarser
    /// than its own near `0`. Pins both halves: adjacent similarities TIE, and
    /// nowhere do they INVERT.
    #[test]
    fn the_cosine_squash_ties_near_its_ends_and_inverts_nowhere() {
        // The edge of the type: the two largest similarities at or below 1.0
        // serve one number, so "strictly increasing" is false there.
        let below = f32::from_bits(1.0f32.to_bits() - 1);
        assert_eq!(
            normalize_cosine(below, w().base_scale),
            normalize_cosine(1.0, w().base_scale)
        );
        assert!(1.0f32 - below < 1e-7, "control: {below} really is adjacent");

        // It ties across the range, not only at the edge, and never inverts.
        let mut ties = 0u64;
        let mut pairs = 0u64;
        let mut previous = normalize_cosine(-1.0, w().base_scale);
        for step in 0..=200_000u32 {
            #[allow(clippy::cast_precision_loss)]
            let similarity = -1.0 + f64::from(step) as f32 / 100_000.0;
            let next = normalize_cosine(similarity, w().base_scale);
            assert!(next >= previous, "the squash inverted at step {step}");
            pairs += 1;
            if next == previous {
                ties += 1;
            }
            previous = next;
        }
        assert!(
            ties > 0,
            "{ties} of {pairs} sampled pairs tie — the claim would be strict increase"
        );
    }

    /// The saturation point is a RATIO, so it is reachable BY DECLARATION: a
    /// small enough `relevance_half_saturation` pushes a whole real corpus into
    /// the flat end and collapses its ordering. The domain cannot refuse this —
    /// where a corpus's useful range sits is a property of the CORPUS, not of
    /// the declaration — so it is measured and stated instead.
    #[test]
    fn a_small_declared_half_saturation_collapses_the_measured_bm25_range() {
        // Sample the measured span (tests/it/bm25_range_probe.rs) log-uniformly and
        // count how many distinct served scores survive.
        let distinct = |half_saturation: f64| {
            let half_saturation = PositiveWeight::new(half_saturation).unwrap();
            (0..1_000)
                .map(|step| {
                    #[allow(clippy::cast_possible_truncation)]
                    let relevance = 10f64.powf(-5.7 + f64::from(step) * 0.0067) as f32;
                    normalize_relevance(relevance, half_saturation, w().base_scale).to_bits()
                })
                .collect::<std::collections::BTreeSet<_>>()
                .len()
        };
        assert_eq!(
            distinct(w().relevance_half_saturation.get()),
            1_000,
            "control: the shipped declaration separates every sample"
        );
        // Resolution degrades monotonically as the declaration shrinks — there
        // is no cliff to sit safely beside — and the end of it is one score for
        // the entire corpus.
        let mut previous = usize::MAX;
        for exponent in [0i32, -3, -6, -9, -12, -15] {
            let next = distinct(10f64.powi(exponent));
            assert!(next <= previous, "resolution rose at 1e{exponent}");
            previous = next;
        }
        assert_eq!(
            distinct(1e-15),
            1,
            "a small enough declaration must collapse the whole range to one score"
        );
    }

    #[test]
    fn blend_partial_veracity_weight_leaves_a_retracted_hit_its_declared_share() {
        // An operator declaring w < 1 declares how much veracity weighs; the
        // gate must not compile that choice away.
        let weights = BlendWeights {
            veracity_weight: uw(0.25),
            activation_weight: uw(0.0),
            ..w()
        };
        let retracted = hit_v("retracted", 4.0, Some(0.0));
        let ranked = blend(
            staged(vec![retracted]),
            &HashMap::new(),
            &weights,
            Snapshot::committed(1).unwrap(),
        );
        assert_eq!(
            ranked.as_slice()[0].score,
            3.0,
            "(1 - 0.25) of the 4.0 base relevance must survive the declared weight"
        );
    }

    /// What the [`Normalized`] seal buys, measured on both sides. Skipping the
    /// normalisation stage inverts suppression: the multiplicative gate makes a
    /// NEGATIVE base LESS negative, so the refuted hit rises above a clean one
    /// that was further away. Outside this crate the left-hand call no longer
    /// compiles (the `blend` doctest); in here it still can, which is what lets
    /// the inversion be shown rather than argued.
    #[test]
    fn the_normalisation_stage_is_what_stops_the_gate_promoting_a_refuted_hit() {
        let pair = || {
            vec![
                hit_v("refuted", -0.3, Some(0.0)),
                hit_v("clean", -0.8, None),
            ]
        };
        let order = |ranked: Ranked| {
            ranked
                .as_slice()
                .iter()
                .map(|h| h.name.to_string())
                .collect::<Vec<_>>()
        };
        let now = Snapshot::committed(1).unwrap();
        assert_eq!(
            order(blend(staged(pair()), &HashMap::new(), &w(), now)),
            vec!["refuted", "clean"],
            "control: on a raw cosine base the gate PROMOTES the refuted hit"
        );
        assert_eq!(
            order(blend(
                Normalized::from_cosine(pair(), w().base_scale),
                &HashMap::new(),
                &w(),
                now
            )),
            vec!["clean", "refuted"],
            "through the stage, suppression holds"
        );
    }

    #[test]
    fn blend_activation_multiplier_never_reaches_zero_floor_holds() {
        // A cold, unasserted hit's blended score stays strictly positive: the
        // activation floor keeps r ≥ (1-w)+w·floor > 0, so no node is buried.
        let cold = hit_v("cold", 4.0, None);
        let ranked = blend(
            staged(vec![cold]),
            &HashMap::new(),
            &w(),
            Snapshot::committed(10_000).unwrap(),
        );
        let ranked = ranked.as_slice();
        assert!(
            ranked[0].score > 0.0,
            "floored activation must keep the score above zero, got {}",
            ranked[0].score
        );
    }
}
