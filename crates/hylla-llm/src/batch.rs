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
/// };
/// ```
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BatchLimits {
    /// Token budget for the sum of one request's inputs.
    pub max_batch_tokens: NonZeroUsize,
    /// Optional cap on inputs per request — providers that bound array length
    /// independently of tokens. `None` = the token budget alone decides.
    pub max_batch_items: Option<NonZeroUsize>,
}

/// One request per range: contiguous, ordered index spans over the planner's
/// input, covering every index exactly once.
pub type BatchPlan = Vec<Range<usize>>;

/// Partitions `counts` into contiguous index ranges, each within `limits`.
///
/// Ranges are contiguous, non-overlapping, in input order, and cover every
/// index: the caller's slots stay index-preserving and nothing is dropped.
/// An item whose own count exceeds the budget becomes a singleton range rather
/// than being skipped — the per-item cap, not the planner, rejects inputs.
#[must_use]
pub fn plan_batches(counts: &[usize], limits: BatchLimits) -> BatchPlan {
    let budget = limits.max_batch_tokens.get();
    let mut plan: BatchPlan = Vec::new();
    let mut start = 0;
    let mut sum = 0usize;

    for (i, &count) in counts.iter().enumerate() {
        // A non-empty open batch may close; an empty one always takes the item,
        // which is what makes an over-budget item a singleton instead of a drop.
        if i > start {
            // A total too large to represent is within NO budget; saturating
            // here would clamp it to a value that compares as fitting.
            let fits_tokens = sum.checked_add(count).is_some_and(|total| total <= budget);
            let fits_items = limits
                .max_batch_items
                .is_none_or(|max| i - start < max.get());
            if !(fits_tokens && fits_items) {
                plan.push(start..i);
                start = i;
                sum = 0;
            }
        }
        // An open batch already proved its total representable, and a batch that
        // just closed restarts from zero — so the fallback is the fresh item.
        sum = sum.checked_add(count).unwrap_or(count);
    }
    if start < counts.len() {
        plan.push(start..counts.len());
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
        }
    }

    /// Exact-partition oracle, derived from the INPUT only (never from the
    /// planner's own output shape): the plan must read back as `0..len` when its
    /// ranges are walked in order.
    fn assert_exact_partition(counts: &[usize], plan: &[Range<usize>]) {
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
            let plan = plan_batches(counts, limits(budget, items));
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
        assert_eq!(plan_batches(&[6, 4], limits(10, None)), vec![0..2]);
        assert_eq!(plan_batches(&[6, 5], limits(10, None)), vec![0..1, 1..2]);
    }

    #[test]
    fn lone_over_budget_item_is_a_singleton_never_a_drop() {
        // The per-item cap in `guard` rejects this input; the planner must hand
        // it through so that decision happens, not swallow it.
        let plan = plan_batches(&[99], limits(10, None));
        assert_eq!(plan, vec![0..1]);
        assert_exact_partition(&[99], &plan);
    }

    #[test]
    fn over_budget_offender_in_the_middle_is_isolated_and_siblings_survive() {
        let counts = [2, 99, 3];
        let plan = plan_batches(&counts, limits(10, None));
        assert_eq!(plan, vec![0..1, 1..2, 2..3]);
        assert_exact_partition(&counts, &plan);
    }

    #[test]
    fn ranges_follow_input_order() {
        // Order stability is a CONTRACT: guard slots are index-preserving, so a
        // reordering plan would mis-attribute every outcome.
        let counts = [9, 1, 9, 1];
        let plan = plan_batches(&counts, limits(10, None));
        assert_eq!(plan, vec![0..2, 2..4]);
        assert!(plan.windows(2).all(|w| w[0].end == w[1].start));
    }
}
