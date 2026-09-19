//! Aggregate-budget batch planner for the embeddings pre-flight (DL-227).
//!
//! Why separate and PURE: no I/O, no clock, no ambient state — so every
//! boundary (empty, exact fit, over-by-one, lone offender) is exhaustively
//! testable without a provider. [`crate::guard::guard_embed`] already computes
//! a token count per input; this planner consumes those counts and never
//! re-tokenizes.
//!
//! Scope boundary: the aggregate budget is a REQUEST-SHAPE bound, not a
//! rejection authority. The per-item cap in [`crate::guard`] is what refuses an
//! input; an item over the whole aggregate budget is still emitted here, as its
//! own singleton, so the guard's decision is never preempted and no index ever
//! vanishes (SPEC §1.1.22 NO SILENT CAPS). Reporting the resulting partition is
//! the caller's job — a pure function cannot log without becoming impure.

use std::num::NonZeroUsize;
use std::ops::Range;

/// Declared per-model aggregate bounds on ONE embedding request (SPEC §1.1.25 —
/// thresholds are per-model, never a universal constant). Carries no default:
/// every value arrives from the caller's declaration.
///
/// `NonZeroUsize` is the zero-budget refusal: a zero aggregate budget is
/// unrepresentable, so the planner can neither loop forever nor degrade to a
/// silently unlimited batch.
///
/// ```compile_fail
/// use hylla_llm::batch::BatchLimits;
/// let _ = BatchLimits {
///     max_batch_tokens: 0,
///     max_batch_items: None,
///     max_batch_bytes: None,
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchLimits {
    /// Token budget for the sum of one request's inputs.
    pub max_batch_tokens: NonZeroUsize,
    /// Optional cap on inputs per request — providers that bound array length
    /// independently of tokens. `None` = the token budget alone decides.
    pub max_batch_items: Option<NonZeroUsize>,
    /// Optional cap on the summed UTF-8 bytes of one request's inputs.
    ///
    /// Exists because a provider may enforce its per-request "token" cap with a
    /// byte-derived ESTIMATE rather than its own tokenizer: OpenAI's embeddings
    /// cap counts `sum(utf8_bytes) / 4`, which on English prose runs ~17% above
    /// the true cl100k count, so a token-only planner admits requests the
    /// provider refuses. No local tokenizer can match that figure; only a byte
    /// bound can. `None` = no byte axis.
    pub max_batch_bytes: Option<NonZeroUsize>,
}

/// What one input costs against [`BatchLimits`]: its local token count and its
/// UTF-8 byte length. Both are carried because the two budgets are independent
/// and neither can be derived from the other for arbitrary text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ItemCost {
    /// Local tokenizer count for the input.
    pub tokens: usize,
    /// UTF-8 byte length of the input as sent on the wire.
    pub bytes: usize,
}

/// One request per range: contiguous, ordered index spans over the planner's
/// input, covering every index exactly once.
pub type BatchPlan = Vec<Range<usize>>;

/// Partitions `costs` into contiguous index ranges, each within `limits`.
///
/// Ranges are contiguous, non-overlapping, in input order, and cover every
/// index: the caller's slots stay index-preserving and nothing is dropped.
/// An item whose own cost exceeds a budget becomes a singleton range rather
/// than being skipped — the per-item cap, not the planner, rejects inputs.
#[must_use]
pub fn plan_batches(costs: &[ItemCost], limits: BatchLimits) -> BatchPlan {
    let token_budget = limits.max_batch_tokens.get();
    let mut plan: BatchPlan = Vec::new();
    let mut start = 0;
    let mut tokens = 0usize;
    let mut bytes = 0usize;

    for (i, cost) in costs.iter().enumerate() {
        // A non-empty open batch may close; an empty one always takes the item,
        // which is what makes an over-budget item a singleton instead of a drop.
        if i > start {
            // A total too large to represent is within NO budget; saturating
            // here would clamp it to a value that compares as fitting.
            let fits_tokens = tokens
                .checked_add(cost.tokens)
                .is_some_and(|total| total <= token_budget);
            let fits_bytes = limits.max_batch_bytes.is_none_or(|max| {
                bytes
                    .checked_add(cost.bytes)
                    .is_some_and(|total| total <= max.get())
            });
            let fits_items = limits
                .max_batch_items
                .is_none_or(|max| i - start < max.get());
            if !(fits_tokens && fits_bytes && fits_items) {
                plan.push(start..i);
                start = i;
                tokens = 0;
                bytes = 0;
            }
        }
        // An open batch already proved its totals representable, and a batch that
        // just closed restarts from zero — so the fallback is the fresh item.
        tokens = tokens.checked_add(cost.tokens).unwrap_or(cost.tokens);
        bytes = bytes.checked_add(cost.bytes).unwrap_or(cost.bytes);
    }
    if start < costs.len() {
        plan.push(start..costs.len());
    }
    plan
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts, token budget, item cap, expected partition as `(start, end)`
    /// pairs — the pairs keep every expected boundary literal in the table.
    type PartitionCase = (
        &'static [usize],
        usize,
        Option<usize>,
        &'static [(usize, usize)],
    );

    fn limits(tokens: usize, items: Option<usize>) -> BatchLimits {
        BatchLimits {
            max_batch_tokens: NonZeroUsize::new(tokens).expect("test budget is non-zero"),
            max_batch_items: items.map(|i| NonZeroUsize::new(i).expect("test item cap non-zero")),
            max_batch_bytes: None,
        }
    }

    fn with_bytes(mut limits: BatchLimits, bytes: usize) -> BatchLimits {
        limits.max_batch_bytes = Some(NonZeroUsize::new(bytes).expect("test byte cap non-zero"));
        limits
    }

    /// Token-only costs: the byte axis is zero so these cases exercise the
    /// token and item bounds alone.
    fn costs(counts: &[usize]) -> Vec<ItemCost> {
        counts
            .iter()
            .map(|&tokens| ItemCost { tokens, bytes: 0 })
            .collect()
    }

    fn priced(pairs: &[(usize, usize)]) -> Vec<ItemCost> {
        pairs
            .iter()
            .map(|&(tokens, bytes)| ItemCost { tokens, bytes })
            .collect()
    }

    #[test]
    fn byte_bound_splits_a_batch_the_token_budget_admits() {
        // Tokens fit 10 easily; bytes 6+6 exceed 10, so the byte axis alone splits.
        let plan = plan_batches(&priced(&[(1, 6), (1, 6)]), with_bytes(limits(10, None), 10));
        assert_eq!(plan, vec![0..1, 1..2]);
    }

    #[test]
    fn byte_bound_exact_fit_stays_one_batch_and_one_over_splits() {
        let exact = plan_batches(&priced(&[(1, 6), (1, 4)]), with_bytes(limits(10, None), 10));
        assert_eq!(exact, vec![0..2]);
        let over = plan_batches(&priced(&[(1, 6), (1, 5)]), with_bytes(limits(10, None), 10));
        assert_eq!(over, vec![0..1, 1..2]);
    }

    #[test]
    fn lone_over_byte_budget_item_is_a_singleton_never_a_drop() {
        let items = priced(&[(1, 2), (1, 99), (1, 3)]);
        let plan = plan_batches(&items, with_bytes(limits(10, None), 10));
        assert_eq!(plan, vec![0..1, 1..2, 2..3]);
        assert_exact_partition(&items, &plan);
    }

    #[test]
    fn byte_total_overflow_is_within_no_budget() {
        let plan = plan_batches(
            &priced(&[(0, usize::MAX), (0, 1)]),
            with_bytes(limits(10, None), usize::MAX),
        );
        assert_eq!(plan, vec![0..1, 1..2]);
    }

    /// Exact-partition oracle, derived from the INPUT only (never from the
    /// planner's own output shape): the plan must read back as `0..len` when its
    /// ranges are walked in order.
    fn assert_exact_partition<T>(counts: &[T], plan: &[Range<usize>]) {
        let mut cursor = 0;
        for range in plan {
            assert!(range.start < range.end, "empty range in plan: {plan:?}");
            assert_eq!(range.start, cursor, "non-contiguous plan: {plan:?}");
            cursor = range.end;
        }
        assert_eq!(cursor, counts.len(), "plan does not cover input: {plan:?}");
    }

    #[test]
    fn plan_partitions_exactly_and_respects_budget() {
        let table: [PartitionCase; 8] = [
            // Running total overflows: unrepresentable is not within budget, so
            // the pair splits rather than clamping to a total that "fits".
            (&[usize::MAX, 1], usize::MAX, None, &[(0, 1), (1, 2)]),
            (&[2, 99, 3], 10, None, &[(0, 1), (1, 2), (2, 3)]),
            (&[], 10, None, &[]),
            (&[3], 10, None, &[(0, 1)]),
            (&[5, 5], 10, None, &[(0, 2)]),
            (&[5, 5, 1], 10, None, &[(0, 2), (2, 3)]),
            (&[4, 4, 4, 4], 8, None, &[(0, 2), (2, 4)]),
            (&[1, 1, 1, 1], 100, Some(3), &[(0, 3), (3, 4)]),
        ];
        for (counts, budget, items, expected) in table {
            let plan = plan_batches(&costs(counts), limits(budget, items));
            assert_exact_partition(counts, &plan);
            let expected: BatchPlan = expected.iter().map(|&(start, end)| start..end).collect();
            assert_eq!(plan, expected, "counts={counts:?} budget={budget}");
            for range in &plan {
                let sum: usize = counts[range.clone()].iter().sum();
                let lone_offender = range.len() == 1 && sum > budget;
                assert!(
                    sum <= budget || lone_offender,
                    "multi-item range over budget: {range:?} sum={sum}"
                );
            }
        }
    }

    #[test]
    fn empty_input_yields_empty_plan() {
        assert!(plan_batches(&[], limits(1, None)).is_empty());
    }

    #[test]
    fn exact_fit_stays_one_batch_and_one_over_splits() {
        assert_eq!(plan_batches(&costs(&[6, 4]), limits(10, None)), vec![0..2]);
        assert_eq!(
            plan_batches(&costs(&[6, 5]), limits(10, None)),
            vec![0..1, 1..2]
        );
    }

    #[test]
    fn lone_over_budget_item_is_a_singleton_never_a_drop() {
        // The per-item cap in `guard` rejects this input; the planner must hand
        // it through so that decision happens, not swallow it.
        let plan = plan_batches(&costs(&[99]), limits(10, None));
        assert_eq!(plan, vec![0..1]);
        assert_exact_partition(&[99], &plan);
    }

    #[test]
    fn over_budget_offender_in_the_middle_is_isolated_and_siblings_survive() {
        let counts = [2, 99, 3];
        let plan = plan_batches(&costs(&counts), limits(10, None));
        assert_eq!(plan, vec![0..1, 1..2, 2..3]);
        assert_exact_partition(&counts, &plan);
    }

    #[test]
    fn ranges_follow_input_order() {
        // Order stability is a CONTRACT: guard slots are index-preserving, so a
        // reordering plan would mis-attribute every outcome.
        let counts = [9, 1, 9, 1];
        let plan = plan_batches(&costs(&counts), limits(10, None));
        assert_eq!(plan, vec![0..2, 2..4]);
        assert!(plan.windows(2).all(|w| w[0].end == w[1].start));
    }
}
